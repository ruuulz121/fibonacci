//! Carregador de módulos e compilação incremental da linguagem fibonacci.
//!
//! Cada arquivo `.fib` é um módulo isolado. Este módulo:
//!   - resolve `import`, `import as` e `from ... import` para arquivos reais;
//!   - detecta ciclos de importação e violações de visibilidade (`pub`);
//!   - aplica name mangling determinístico por caminho relativo, eliminando
//!     colisões entre módulos sem alterar os backends (VM e nativo recebem
//!     exatamente a mesma AST achatada);
//!   - mantém cache persistente em `.fib_cache/v1`: módulos cujo código e cujas
//!     dependências diretas não mudaram são lidos do cache sem lexar, parsear
//!     nem resolver; artefatos de `build`/`build-native` são reutilizados quando
//!     o fingerprint do grafo completo é idêntico.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::ast::*;
use crate::builtins;
use crate::serializacao_ast::{desserializar_declaracoes, serializar_declaracoes};
use crate::{lexer, parser};

/// Versão do formato de cache (invalidada quando a AST muda).
const VERSAO_CACHE: &str = "FIBCACHE1";
/// Versão do compilador usada no fingerprint de artefatos.
const VERSAO_COMPILADOR: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone)]
pub struct OpcoesCache {
    pub usar_cache: bool,
}

impl Default for OpcoesCache {
    fn default() -> Self {
        Self { usar_cache: true }
    }
}

/// Informações resumidas de um módulo carregado.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct InfoModulo {
    pub relativo: String,
    pub hash: u64,
    pub pacote: String,
    pub prefixo: String,
    pub exporta: Vec<String>,
}

/// Resultado do carregamento de um programa multi-arquivo.
#[derive(Debug, Clone)]
pub struct Programa {
    /// AST achatada, resolvida e mangulada, pronta para type checker,
    /// compilador de bytecode e gerador nativo.
    pub declaracoes: Vec<Declaracao>,
    /// Módulos que participam do programa (ordem topológica: deps primeiro).
    pub modulos: Vec<InfoModulo>,
    /// Quantidade de módulos reprocessados nesta execução.
    pub recompilados: usize,
    /// Quantidade de módulos reaproveitados do cache.
    pub em_cache: usize,
    /// Fingerprint do grafo de módulos (usado para cache de artefatos).
    pub fingerprint: u64,
}

/// Estado interno de um módulo, compartilhado com seus importadores.
#[derive(Debug, Clone)]
struct TabelaModulo {
    relativo: String,
    hash: u64,
    pacote: String,
    prefixo: String,
    /// Símbolos públicos: nome original -> nome mangled.
    exporta: HashMap<String, String>,
    /// Constantes públicas cujo valor é literal, indexadas pelo nome original
    /// (inlinadas no importador, funcionando nos dois backends).
    constantes_lit: HashMap<String, Literal>,
    /// Nomes privados (para mensagens de erro precisas).
    privados: HashSet<String>,
    /// Tipos públicos (struct/enum/trait/alias): nome -> mangled.
    tipos: HashMap<String, String>,
    /// Variações de enum por nome mangled.
    variacoes_enum: HashMap<String, HashSet<String>>,
    /// Dependências diretas: (caminho relativo, hash do conteúdo).
    imports: Vec<(String, u64)>,
    /// Declarações já resolvidas e manguladas deste módulo.
    declaracoes: Vec<Declaracao>,
}

/// Ambiente de resolução de referências dentro de um módulo.
struct ContextoResolucao {
    /// Nomes não qualificados visíveis: local -> (mangled, literal opcional).
    simbolos: HashMap<String, (String, Option<Literal>)>,
    /// Apelidos de namespace: apelido -> prefixo do módulo.
    namespaces: HashMap<String, String>,
    /// Tabelas dos módulos importados, indexadas pelo prefixo.
    por_prefixo: HashMap<String, TabelaModulo>,
    /// Tipos conhecidos: nome local -> mangled.
    tipos: HashMap<String, String>,
    /// Variações de enum conhecidas: nome mangled -> variações.
    variacoes_enum: HashMap<String, HashSet<String>>,
    /// Literais de constantes definidas neste módulo, por nome mangled.
    constantes_lit: HashMap<String, Literal>,
    /// Módulo de origem de cada nome importado (para mensagens de conflito).
    origem_simbolo: HashMap<String, String>,
    /// Escopos de variáveis locais (parâmetros, `let`, patterns).
    locais: Vec<HashSet<String>>,
    /// Nome do arquivo de origem para mensagens de erro.
    origem: String,
}

/// Carregador de um grafo de módulos a partir do arquivo de entrada.
struct Carregador {
    raiz: PathBuf,
    cache_dir: PathBuf,
    usar_cache: bool,
    modulos: HashMap<PathBuf, TabelaModulo>,
    pilha: Vec<PathBuf>,
    recompilados: usize,
    em_cache: usize,
}

/// FNV-1a de 64 bits sobre bytes.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn hash_texto(s: &str) -> u64 {
    fnv1a(s.as_bytes())
}

/// Prefixo de mangling estável para um módulo identificado pelo caminho relativo.
fn prefixo_do_modulo(relativo: &str) -> String {
    format!("@m{:016x}.", hash_texto(relativo))
}

/// Raiz do projeto: sobe procurando `lume.toml`, ou usa o diretório do entrypoint.
fn descobrir_raiz(entrada: &Path) -> PathBuf {
    let dir = entrada.parent().unwrap_or_else(|| Path::new("."));
    let absoluto = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let mut atual = absoluto.as_path();
    loop {
        if atual.join("lume.toml").is_file() {
            return atual.to_path_buf();
        }
        match atual.parent() {
            Some(pai) => atual = pai,
            None => break,
        }
    }
    absoluto
}

/// Caminho estável de um arquivo relativo à raiz (para chaves de cache).
fn caminho_relativo(caminho: &Path, raiz: &Path) -> String {
    match caminho.strip_prefix(raiz) {
        Ok(r) => r.to_string_lossy().replace('\\', "/"),
        Err(_) => caminho.to_string_lossy().replace('\\', "/"),
    }
}

/// Extrai o nome do pacote da diretiva `package ...;` no início do fonte.
fn extrair_pacote(codigo: &str) -> String {
    for linha in codigo.lines() {
        let t = linha.trim();
        if let Some(resto) = t.strip_prefix("package") {
            let nome = resto.trim().trim_end_matches(';').trim();
            if !nome.is_empty() {
                return nome.to_string();
            }
        }
        if !t.is_empty() && !t.starts_with("//") {
            break;
        }
    }
    String::new()
}

/// Resolve uma especificação de módulo para um arquivo `.fib` existente.
fn resolver_caminho(espec: &str, dir_atual: &Path, raiz: &Path) -> Result<PathBuf, String> {
    let mut candidatos = Vec::new();
    if espec.contains('/') || espec.contains('\\') || espec.ends_with(".fib") {
        candidatos.push(dir_atual.join(espec));
        candidatos.push(raiz.join(espec));
        candidatos.push(raiz.join("src").join(espec));
    } else {
        let partes: Vec<&str> = espec.split('.').collect();
        let com_barras = partes.join("/");
        candidatos.push(dir_atual.join(format!("{}.fib", com_barras)));
        candidatos.push(dir_atual.join(&com_barras).join("mod.fib"));
        candidatos.push(raiz.join(format!("{}.fib", com_barras)));
        candidatos.push(raiz.join("src").join(format!("{}.fib", com_barras)));
        candidatos.push(raiz.join(&com_barras).join("mod.fib"));
    }

    for c in &candidatos {
        if c.is_file() {
            return Ok(c.canonicalize().unwrap_or_else(|_| c.clone()));
        }
    }
    let locais: Vec<String> = candidatos.iter()
        .map(|c| c.to_string_lossy().to_string())
        .collect();
    Err(format!(
        "módulo não encontrado: '{}' (procurado em: {})",
        espec,
        locais.join(", ")
    ))
}

/// Nome de namespace derivado de uma especificação de importação.
fn nome_namespace(espec: &str) -> String {
    let limpo = espec.trim_end_matches(".fib");
    let ultimo = limpo.rsplit(|c| c == '/' || c == '\\' || c == '.').next().unwrap_or(limpo);
    ultimo.to_string()
}

impl Carregador {
    fn novo(entrada: &Path, usar_cache: bool) -> Self {
        let raiz = descobrir_raiz(entrada);
        let cache_dir = raiz.join(".fib_cache").join("v1");
        Self {
            raiz,
            cache_dir,
            usar_cache,
            modulos: HashMap::new(),
            pilha: Vec::new(),
            recompilados: 0,
            em_cache: 0,
        }
    }

    /// Carrega um módulo (recursivamente) e retorna seu prefixo de mangling.
    fn carregar(&mut self, caminho: &Path, eh_entrada: bool) -> Result<String, String> {
        let canonico = caminho.canonicalize()
            .map_err(|e| format!("não foi possível abrir '{}': {}", caminho.display(), e))?;

        if let Some(t) = self.modulos.get(&canonico) {
            return Ok(t.prefixo.clone());
        }
        if let Some(pos) = self.pilha.iter().position(|p| p == &canonico) {
            let ciclo: Vec<String> = self.pilha[pos..].iter()
                .map(|p| caminho_relativo(p, &self.raiz))
                .chain(std::iter::once(caminho_relativo(&canonico, &self.raiz)))
                .collect();
            return Err(format!("ciclo de importação detectado: {}", ciclo.join(" -> ")));
        }

        let relativo = caminho_relativo(&canonico, &self.raiz);
        let conteudo = fs::read(&canonico)
            .map_err(|e| format!("não foi possível ler '{}': {}", canonico.display(), e))?;
        let codigo = String::from_utf8(conteudo.clone())
            .map_err(|e| format!("arquivo '{}' não é UTF-8 válido: {}", relativo, e))?;
        let hash = fnv1a(&conteudo);
        let prefixo = prefixo_do_modulo(&relativo);

        // Tenta reaproveitar o cache de AST deste módulo.
        if self.usar_cache {
            match self.ler_cache(&relativo, hash, &prefixo) {
                Ok(Some(tabela)) => {
                    // Valida as dependências diretas antes de aceitar o cache:
                    // se qualquer uma mudou, o módulo precisa ser re-resolvido.
                    let deps_ok = tabela.imports.iter().all(|(dep_rel, dep_hash)| {
                        match resolver_caminho(dep_rel, canonico.parent().unwrap_or(&self.raiz), &self.raiz) {
                            Ok(p) => fs::read(&p).map(|b| fnv1a(&b) == *dep_hash).unwrap_or(false),
                            Err(_) => false,
                        }
                    });
                    if deps_ok {
                        self.pilha.push(canonico.clone());
                        for (dep_rel, _) in &tabela.imports {
                            let dep_caminho = resolver_caminho(
                                dep_rel,
                                canonico.parent().unwrap_or(&self.raiz),
                                &self.raiz,
                            )?;
                            self.carregar(&dep_caminho, false)?;
                        }
                        self.pilha.pop();
                        self.em_cache += 1;
                        self.modulos.insert(canonico, tabela);
                        return Ok(prefixo);
                    }
                }
                Ok(None) => {}
                Err(_) => { /* cache corrompido: recompila */ }
            }
        }

        // Cache miss: léxico + sintaxe + resolução completa.
        let mut lex = lexer::Lexer::new(&codigo);
        let tokens = lex.tokenizar()
            .map_err(|e| format!("Erro léxico em '{}': {}", relativo, e))?;
        let mut p = parser::Parser::new(tokens);
        let declaracoes_brutas = p.parse()
            .map_err(|e| format!("Erro de sintaxe em '{}': {}", relativo, e))?;
        let pacote = extrair_pacote(&codigo);

        self.pilha.push(canonico.clone());
        let dir_atual = canonico.parent().unwrap_or(&self.raiz).to_path_buf();

        // Carrega todas as dependências declaradas, montando o grafo.
        let mut imports_declarados: Vec<(Declaracao, TabelaModulo, String)> = Vec::new();
        let mut imports_diretos: Vec<(String, u64)> = Vec::new();
        for decl in &declaracoes_brutas {
            if let Declaracao::Importacao { modulo, .. } = decl {
                let dep_caminho = resolver_caminho(modulo, &dir_atual, &self.raiz)?;
                let dep_prefixo = self.carregar(&dep_caminho, false)?;
                let dep_tabela = self.modulos.get(&dep_caminho)
                    .ok_or_else(|| format!("falha interna ao carregar '{}'", modulo))?
                    .clone();
                let dep_rel = dep_tabela.relativo.clone();
                let dep_hash = dep_tabela.hash;
                imports_diretos.push((dep_rel, dep_hash));
                imports_declarados.push((decl.clone(), dep_tabela, dep_prefixo));
            }
        }

        let tabela = self.resolver_modulo(
            canonico.clone(),
            relativo,
            hash,
            pacote,
            prefixo.clone(),
            declaracoes_brutas,
            imports_declarados,
            imports_diretos,
            eh_entrada,
        )?;

        self.pilha.pop();
        self.escrever_cache(&tabela);
        self.recompilados += 1;
        self.modulos.insert(canonico, tabela);
        Ok(prefixo)
    }

    fn arquivo_cache(&self, relativo: &str) -> PathBuf {
        self.cache_dir.join(format!("{:016x}.ast", hash_texto(relativo)))
    }

    fn ler_cache(&self, relativo: &str, hash: u64, prefixo: &str) -> Result<Option<TabelaModulo>, String> {
        let bytes = match fs::read(self.arquivo_cache(relativo)) {
            Ok(b) => b,
            Err(_) => return Ok(None),
        };
        // Cabeçalho textual terminado por '\n', seguido da AST binária.
        let mut pos = 0usize;
        let linha = |bytes: &[u8], pos: &mut usize| -> Result<String, String> {
            let inicio = *pos;
            while *pos < bytes.len() && bytes[*pos] != b'\n' {
                *pos += 1;
            }
            if *pos >= bytes.len() {
                return Err("cache truncado".to_string());
            }
            let s = std::str::from_utf8(&bytes[inicio..*pos])
                .map_err(|_| "cache inválido".to_string())?
                .to_string();
            *pos += 1;
            Ok(s)
        };
        if linha(&bytes, &mut pos)? != VERSAO_CACHE {
            return Ok(None);
        }
        let h = linha(&bytes, &mut pos)?.parse::<u64>().map_err(|_| "hash inválido".to_string())?;
        if h != hash {
            return Ok(None);
        }
        let rel = linha(&bytes, &mut pos)?;
        if rel != relativo {
            return Ok(None);
        }
        let pacote = linha(&bytes, &mut pos)?;
        let pref = linha(&bytes, &mut pos)?;
        if pref != prefixo {
            return Ok(None);
        }
        let n_imports = linha(&bytes, &mut pos)?.parse::<usize>().map_err(|_| "contagem inválida".to_string())?;
        let mut imports = Vec::with_capacity(n_imports);
        for _ in 0..n_imports {
            let linha_dep = linha(&bytes, &mut pos)?;
            let (dep_rel, dep_hash) = linha_dep.rsplit_once(' ')
                .ok_or_else(|| "entrada de dependência inválida".to_string())?;
            imports.push((dep_rel.to_string(), dep_hash.parse::<u64>().map_err(|_| "hash inválido".to_string())?));
        }
        let n_exporta = linha(&bytes, &mut pos)?.parse::<usize>().map_err(|_| "contagem inválida".to_string())?;
        let mut exporta = HashMap::new();
        for _ in 0..n_exporta {
            let s = linha(&bytes, &mut pos)?;
            let (nome, mangled) = s.rsplit_once(' ')
                .ok_or_else(|| "entrada de símbolo inválida".to_string())?;
            exporta.insert(nome.to_string(), mangled.to_string());
        }
        let n_privados = linha(&bytes, &mut pos)?.parse::<usize>().map_err(|_| "contagem inválida".to_string())?;
        let mut privados = HashSet::new();
        for _ in 0..n_privados {
            privados.insert(linha(&bytes, &mut pos)?);
        }
        let n_tipos = linha(&bytes, &mut pos)?.parse::<usize>().map_err(|_| "contagem inválida".to_string())?;
        let mut tipos = HashMap::new();
        for _ in 0..n_tipos {
            let s = linha(&bytes, &mut pos)?;
            let (nome, mangled) = s.rsplit_once(' ')
                .ok_or_else(|| "entrada de tipo inválida".to_string())?;
            tipos.insert(nome.to_string(), mangled.to_string());
        }
        let n_const = linha(&bytes, &mut pos)?.parse::<usize>().map_err(|_| "contagem inválida".to_string())?;
        let mut constantes_lit = HashMap::new();
        for _ in 0..n_const {
            let s = linha(&bytes, &mut pos)?;
            let (nome, valor) = s.rsplit_once(' ')
                .ok_or_else(|| "entrada de constante inválida".to_string())?;
            if let Some(lit) = decodificar_literal_curto(valor) {
                constantes_lit.insert(nome.to_string(), lit);
            }
        }
        let n_enums = linha(&bytes, &mut pos)?.parse::<usize>().map_err(|_| "contagem inválida".to_string())?;
        let mut variacoes_enum: HashMap<String, HashSet<String>> = HashMap::new();
        for _ in 0..n_enums {
            let s = linha(&bytes, &mut pos)?;
            let (nome, vars) = s.split_once(' ')
                .ok_or_else(|| "entrada de enum inválida".to_string())?;
            variacoes_enum.insert(
                nome.to_string(),
                vars.split(',').filter(|v| !v.is_empty()).map(|v| v.to_string()).collect(),
            );
        }
        let declaracoes = desserializar_declaracoes(&bytes[pos..])?;
        Ok(Some(TabelaModulo {
            relativo: relativo.to_string(),
            hash,
            pacote,
            prefixo: prefixo.to_string(),
            exporta,
            constantes_lit,
            privados,
            tipos,
            variacoes_enum,
            imports,
            declaracoes,
        }))
    }

    fn escrever_cache(&self, t: &TabelaModulo) {
        if !self.usar_cache {
            return;
        }
        if fs::create_dir_all(&self.cache_dir).is_err() {
            return;
        }
        let mut out = String::new();
        out.push_str(VERSAO_CACHE); out.push('\n');
        out.push_str(&format!("{}\n", t.hash));
        out.push_str(&t.relativo); out.push('\n');
        out.push_str(&t.pacote); out.push('\n');
        out.push_str(&t.prefixo); out.push('\n');
        out.push_str(&format!("{}\n", t.imports.len()));
        for (rel, h) in &t.imports {
            out.push_str(&format!("{} {}\n", rel, h));
        }
        out.push_str(&format!("{}\n", t.exporta.len()));
        let mut exporta: Vec<_> = t.exporta.iter().collect();
        exporta.sort();
        for (k, v) in exporta {
            out.push_str(&format!("{} {}\n", k, v));
        }
        out.push_str(&format!("{}\n", t.privados.len()));
        let mut privados: Vec<_> = t.privados.iter().collect();
        privados.sort();
        for k in privados {
            out.push_str(&format!("{}\n", k));
        }
        out.push_str(&format!("{}\n", t.tipos.len()));
        let mut tipos: Vec<_> = t.tipos.iter().collect();
        tipos.sort();
        for (k, v) in tipos {
            out.push_str(&format!("{} {}\n", k, v));
        }
        out.push_str(&format!("{}\n", t.constantes_lit.len()));
        let mut consts: Vec<_> = t.constantes_lit.iter().collect();
        consts.sort_by_key(|(k, _)| *k);
        for (k, v) in consts {
            out.push_str(&format!("{} {}\n", k, codificar_literal_curto(v)));
        }
        let mut enums: Vec<_> = t.variacoes_enum.iter().collect();
        enums.sort_by_key(|(k, _)| *k);
        out.push_str(&format!("{}\n", enums.len()));
        for (k, vars) in enums {
            let mut vs: Vec<_> = vars.iter().cloned().collect();
            vs.sort();
            out.push_str(&format!("{} {}\n", k, vs.join(",")));
        }
        let mut bytes = out.into_bytes();
        bytes.extend_from_slice(&serializar_declaracoes(&t.declaracoes));
        let _ = fs::write(self.arquivo_cache(&t.relativo), bytes);
    }

    /// Resolve e mangula todas as declarações de um módulo.
    #[allow(clippy::too_many_arguments)]
    fn resolver_modulo(
        &self,
        _caminho: PathBuf,
        relativo: String,
        hash: u64,
        pacote: String,
        prefixo: String,
        brutas: Vec<Declaracao>,
        imports_declarados: Vec<(Declaracao, TabelaModulo, String)>,
        imports_diretos: Vec<(String, u64)>,
        eh_entrada: bool,
    ) -> Result<TabelaModulo, String> {
        let mut ctx = ContextoResolucao {
            simbolos: HashMap::new(),
            namespaces: HashMap::new(),
            por_prefixo: HashMap::new(),
            tipos: HashMap::new(),
            variacoes_enum: HashMap::new(),
            constantes_lit: HashMap::new(),
            origem_simbolo: HashMap::new(),
            locais: Vec::new(),
            origem: relativo.clone(),
        };

        // 1) Importações primeiro: seus símbolos podem ser sombreados por
        //    declarações locais do próprio módulo.
        for (decl, dep, dep_prefixo) in &imports_declarados {
            if let Declaracao::Importacao { modulo, simbolos, alias } = decl {
                ctx.por_prefixo.insert(dep_prefixo.clone(), dep.clone());
                let ns = alias.clone().unwrap_or_else(|| nome_namespace(modulo));
                ctx.namespaces.insert(ns.clone(), dep_prefixo.clone());

                if simbolos.is_empty() {
                    // `import foo;` ou `import foo as bar;`
                    if alias.is_none() {
                        for (nome, mangled) in &dep.exporta {
                            if let Some(origem_antiga) = ctx.origem_simbolo.get(nome) {
                                return Err(format!(
                                    "conflito de símbolo '{}' importado de '{}' (já vinha de '{}'); use 'import ... as ...' ou 'from ... import'",
                                    nome, ns, origem_antiga
                                ));
                            }
                            let lit = dep.constantes_lit.get(nome).cloned();
                            ctx.simbolos.insert(nome.clone(), (mangled.clone(), lit));
                            ctx.origem_simbolo.insert(nome.clone(), ns.clone());
                        }
                        for (nome, mangled) in &dep.tipos {
                            ctx.tipos.insert(nome.clone(), mangled.clone());
                        }
                        ctx.variacoes_enum.extend(dep.variacoes_enum.clone());
                    }
                    // `import foo as bar;` mantém apenas o namespace `bar`.
                } else {
                    // `from foo import { a, b as c };`
                    for (orig, local) in simbolos {
                        let mangled = dep.exporta.get(orig).ok_or_else(|| {
                            if dep.privados.contains(orig) {
                                format!(
                                    "símbolo '{}' não é público no módulo '{}' (em '{}')",
                                    orig, modulo, relativo
                                )
                            } else {
                                format!(
                                    "símbolo '{}' não encontrado no módulo '{}' (em '{}')",
                                    orig, modulo, relativo
                                )
                            }
                        })?;
                        let lit = dep.constantes_lit.get(orig).cloned();
                        ctx.simbolos.insert(local.clone(), (mangled.clone(), lit));
                        ctx.origem_simbolo.insert(local.clone(), modulo.clone());
                        if let Some(tipo) = dep.tipos.get(orig) {
                            ctx.tipos.insert(local.clone(), tipo.clone());
                        }
                    }
                }
            }
        }

        // 2) Símbolos próprios (com mangling; `main` do entrypoint permanece "main").
        let mangled_de = |nome: &str| -> String {
            if eh_entrada && nome == "main" {
                "main".to_string()
            } else {
                format!("{}{}", prefixo, nome)
            }
        };
        let mut exporta = HashMap::new();
        let mut privados = HashSet::new();
        let mut tipos_proprios = HashMap::new();
        let mut variacoes_enum = HashMap::new();

        for decl in &brutas {
            let (nome, publico) = match decl {
                Declaracao::VariavelGlobal { nome, publico, .. }
                | Declaracao::Constante { nome, publico, .. }
                | Declaracao::Funcao { nome, publico, .. }
                | Declaracao::Estrutura { nome, publico, .. }
                | Declaracao::Enumeracao { nome, publico, .. }
                | Declaracao::Trait { nome, publico, .. } => (nome, *publico),
                _ => continue,
            };
            let mangled = mangled_de(nome);
            let lit = match decl {
                Declaracao::Constante { valor: Expressao::Literal(l), .. } => Some(l.clone()),
                _ => None,
            };
            ctx.simbolos.insert(nome.clone(), (mangled.clone(), lit.clone()));
            if publico {
                if let Some(l) = lit {
                    ctx.constantes_lit.insert(nome.clone(), l);
                }
            }
            if matches!(decl, Declaracao::Estrutura { .. } | Declaracao::Enumeracao { .. }
                | Declaracao::Trait { .. } | Declaracao::TipoAlias { .. }) {
                ctx.tipos.insert(nome.clone(), mangled.clone());
                tipos_proprios.insert(nome.clone(), mangled.clone());
            }
            if let Declaracao::Enumeracao { variacoes, .. } = decl {
                variacoes_enum.insert(
                    mangled.clone(),
                    variacoes.iter().map(|v| v.nome.clone()).collect(),
                );
            }
            if publico {
                exporta.insert(nome.clone(), mangled);
            } else {
                privados.insert(nome.clone());
            }
        }
        // Métodos de `impl` são registrados com o mangling "Tipo.metodo",
        // mesmo formato usado pelo compilador de bytecode e pelo dispatch.
        for decl in &brutas {
            if let Declaracao::Impl { tipo_alvo, metodos, .. } = decl {
                let tipo_mangled = format!("{}{}", prefixo, tipo_alvo);
                for m in metodos {
                    let chave = format!("{}.{}", tipo_mangled, m.nome);
                    ctx.simbolos.insert(chave.clone(), (chave.clone(), None));
                }
            }
        }
        ctx.variacoes_enum.extend(variacoes_enum.clone());

        // 3) Reescreve referências em todas as declarações.
        let mut resolvidas = Vec::new();
        for decl in &brutas {
            if matches!(decl, Declaracao::Importacao { .. }) {
                continue;
            }
            resolvidas.push(self.resolver_declaracao(decl, &mut ctx, &prefixo, eh_entrada)?);
        }

        Ok(TabelaModulo {
            relativo,
            hash,
            pacote,
            prefixo,
            exporta,
            constantes_lit: ctx.constantes_lit,
            privados,
            tipos: tipos_proprios,
            variacoes_enum,
            imports: imports_diretos,
            declaracoes: resolvidas,
        })
    }

    fn resolver_declaracao(
        &self,
        decl: &Declaracao,
        ctx: &mut ContextoResolucao,
        prefixo: &str,
        eh_entrada: bool,
    ) -> Result<Declaracao, String> {
        let mang = |nome: &str| -> String {
            if eh_entrada && nome == "main" {
                "main".to_string()
            } else {
                format!("{}{}", prefixo, nome)
            }
        };
        Ok(match decl {
            Declaracao::VariavelGlobal { publico, mutavel, nome, tipo, valor } =>
                Declaracao::VariavelGlobal {
                    publico: *publico, mutavel: *mutavel, nome: mang(nome),
                    tipo: resolver_tipo(tipo, ctx),
                    valor: resolver_expressao(valor, ctx)?,
                },
            Declaracao::Constante { publico, nome, tipo, valor } =>
                Declaracao::Constante {
                    publico: *publico, nome: mang(nome),
                    tipo: resolver_tipo(tipo, ctx),
                    valor: resolver_expressao(valor, ctx)?,
                },
            Declaracao::Funcao { publico, assincrono, nome, parametros_tipo, parametros, retorno, corpo } => {
                ctx.locais.push(HashSet::new());
                for (p, _) in parametros {
                    ctx.locais.last_mut().unwrap().insert(p.clone());
                }
                let tipo_ret = retorno.as_ref().map(|t| resolver_tipo(t, ctx));
                let corpo = resolver_bloco(corpo, ctx)?;
                ctx.locais.pop();
                Declaracao::Funcao {
                    publico: *publico, assincrono: *assincrono, nome: mang(nome),
                    parametros_tipo: parametros_tipo.clone(),
                    parametros: parametros.iter().map(|(n, t)| (n.clone(), resolver_tipo(t, ctx))).collect(),
                    retorno: tipo_ret,
                    corpo,
                }
            }
            Declaracao::Estrutura { publico, nome, parametros_tipo, campos } =>
                Declaracao::Estrutura {
                    publico: *publico, nome: mang(nome),
                    parametros_tipo: parametros_tipo.clone(),
                    campos: campos.iter().map(|(n, t)| (n.clone(), resolver_tipo(t, ctx))).collect(),
                },
            Declaracao::Enumeracao { publico, nome, parametros_tipo, variacoes } =>
                Declaracao::Enumeracao {
                    publico: *publico, nome: mang(nome),
                    parametros_tipo: parametros_tipo.clone(),
                    variacoes: variacoes.iter().map(|v| VariacaoEnum {
                        nome: v.nome.clone(),
                        tipos: v.tipos.iter().map(|t| resolver_tipo(t, ctx)).collect(),
                    }).collect(),
                },
            Declaracao::TipoAlias { nome, tipo } =>
                Declaracao::TipoAlias { nome: mang(nome), tipo: resolver_tipo(tipo, ctx) },
            Declaracao::Trait { publico, nome, metodos } =>
                Declaracao::Trait {
                    publico: *publico, nome: mang(nome),
                    metodos: metodos.iter().map(|m| AssinaturaMetodo {
                        nome: m.nome.clone(),
                        parametros: m.parametros.iter().map(|(n, t)| (n.clone(), resolver_tipo(t, ctx))).collect(),
                        retorno: m.retorno.as_ref().map(|t| resolver_tipo(t, ctx)),
                    }).collect(),
                },
            Declaracao::Impl { tipo_alvo, para_tipo, metodos } => {
                let alvo = ctx.tipos.get(tipo_alvo)
                    .cloned()
                    .unwrap_or_else(|| format!("{}{}", prefixo, tipo_alvo));
                let para = para_tipo.as_ref().map(|p| ctx.tipos.get(p).cloned()
                    .unwrap_or_else(|| format!("{}{}", prefixo, p)));
                let mut metodos_res = Vec::new();
                for m in metodos {
                    ctx.locais.push(HashSet::new());
                    for (p, _) in &m.parametros {
                        ctx.locais.last_mut().unwrap().insert(p.clone());
                    }
                    let ret = m.retorno.as_ref().map(|t| resolver_tipo(t, ctx));
                    let params = m.parametros.iter()
                        .map(|(n, t)| (n.clone(), resolver_tipo(t, ctx)))
                        .collect();
                    let corpo = resolver_bloco(&m.corpo, ctx)?;
                    ctx.locais.pop();
                    metodos_res.push(DeclFuncao {
                        assincrono: m.assincrono,
                        nome: m.nome.clone(),
                        parametros: params,
                        retorno: ret,
                        corpo,
                    });
                }
                Declaracao::Impl { tipo_alvo: alvo, para_tipo: para, metodos: metodos_res }
            }
            Declaracao::FuncaoExterna { nome, biblioteca, parametros, retorno, variadica } =>
                Declaracao::FuncaoExterna {
                    nome: nome.clone(), biblioteca: biblioteca.clone(),
                    parametros: parametros.iter().map(|(n, t)| (n.clone(), resolver_tipo(t, ctx))).collect(),
                    retorno: retorno.as_ref().map(|t| resolver_tipo(t, ctx)),
                    variadica: *variadica,
                },
            Declaracao::Importacao { .. } => unreachable!("importações já filtradas"),
        })
    }
}

fn resolver_tipo(tipo: &Tipo, ctx: &ContextoResolucao) -> Tipo {
    match tipo {
        Tipo::Nomeado(n) => Tipo::Nomeado(ctx.tipos.get(n).cloned().unwrap_or_else(|| n.clone())),
        Tipo::Primitivo(_) | Tipo::Generico(_) | Tipo::Dinamico(_) => tipo.clone(),
        Tipo::Array { elemento, tamanho } => Tipo::Array {
            elemento: Box::new(resolver_tipo(elemento, ctx)),
            tamanho: tamanho.clone(),
        },
        Tipo::Vetor(t) => Tipo::Vetor(Box::new(resolver_tipo(t, ctx))),
        Tipo::Tupla(ts) => Tipo::Tupla(ts.iter().map(|t| resolver_tipo(t, ctx)).collect()),
        Tipo::Funcao(args, ret) => Tipo::Funcao(
            args.iter().map(|t| resolver_tipo(t, ctx)).collect(),
            Box::new(resolver_tipo(ret, ctx)),
        ),
        Tipo::Canal(t) => Tipo::Canal(Box::new(resolver_tipo(t, ctx))),
        Tipo::Resultado(ok, err) => Tipo::Resultado(
            Box::new(resolver_tipo(ok, ctx)), Box::new(resolver_tipo(err, ctx)),
        ),
        Tipo::Opcao(t) => Tipo::Opcao(Box::new(resolver_tipo(t, ctx))),
        Tipo::Futuro(t) => Tipo::Futuro(Box::new(resolver_tipo(t, ctx))),
        Tipo::Ponteiro(t) => Tipo::Ponteiro(Box::new(resolver_tipo(t, ctx))),
    }
}

fn eh_local(nome: &str, ctx: &ContextoResolucao) -> bool {
    ctx.locais.iter().any(|escopo| escopo.contains(nome))
}

/// Resolve um símbolo qualificado `namespace::simbolo` ou `Enum::Variacao`.
fn resolver_caminho_modulo(
    modulo: &str,
    simbolo: &str,
    ctx: &ContextoResolucao,
) -> Result<Expressao, String> {
    if let Some(prefixo) = ctx.namespaces.get(modulo) {
        let dep = ctx.por_prefixo.get(prefixo)
            .ok_or_else(|| format!("módulo '{}' não carregado", modulo))?;
        if let Some(mangled) = dep.exporta.get(simbolo) {
            if let Some(lit) = dep.constantes_lit.get(simbolo) {
                return Ok(Expressao::Literal(lit.clone()));
            }
            return Ok(Expressao::Identificador(mangled.clone()));
        }
        if dep.privados.contains(simbolo) {
            return Err(format!(
                "símbolo '{}' não é público no módulo '{}' (em '{}')",
                simbolo, modulo, ctx.origem
            ));
        }
        return Err(format!(
            "símbolo '{}' não encontrado no módulo '{}' (em '{}')",
            simbolo, modulo, ctx.origem
        ));
    }
    if let Some(tipo_mangled) = ctx.tipos.get(modulo) {
        if ctx.variacoes_enum.get(tipo_mangled).map(|v| v.contains(simbolo)).unwrap_or(false) {
            return Ok(Expressao::ConstrucaoEnum {
                enum_nome: tipo_mangled.clone(),
                variacao: simbolo.to_string(),
                argumentos: vec![],
            });
        }
    }
    // Built-in com namespace (`fs::ler_arquivo` → entrada "fs.ler_arquivo"
    // na tabela genérica de built-ins). Namespaces de módulos do usuário
    // (acima) e tipos de enum têm precedência; isto é o fallback para
    // nomes que não são módulo importado nem tipo — o sistema de import
    // de arquivos do usuário não é alterado.
    let nome_builtin = builtins::chave_namespace(modulo, simbolo);
    if builtins::buscar(&nome_builtin).is_some() {
        return Ok(Expressao::Identificador(nome_builtin));
    }
    Err(format!(
        "módulo ou tipo '{}' não importado em '{}' (use 'import {};')",
        modulo, ctx.origem, modulo
    ))
}

fn resolver_bloco(bloco: &Bloco, ctx: &mut ContextoResolucao) -> Result<Bloco, String> {
    let mut comandos = Vec::with_capacity(bloco.comandos.len());
    for c in &bloco.comandos {
        comandos.push(match c {
            Comando::DeclaracaoLocal { mutavel, nome, tipo, valor } => {
                let valor = resolver_expressao(valor, ctx)?;
                if let Some(escopo) = ctx.locais.last_mut() {
                    escopo.insert(nome.clone());
                }
                Comando::DeclaracaoLocal {
                    mutavel: *mutavel, nome: nome.clone(),
                    tipo: tipo.as_ref().map(|t| resolver_tipo(t, ctx)),
                    valor,
                }
            }
            Comando::Expressao(e) => Comando::Expressao(resolver_expressao(e, ctx)?),
            Comando::While { condicao, corpo } => Comando::While {
                condicao: resolver_expressao(condicao, ctx)?,
                corpo: resolver_bloco(corpo, ctx)?,
            },
            Comando::Loop { corpo } => Comando::Loop { corpo: resolver_bloco(corpo, ctx)? },
            Comando::Quebra => Comando::Quebra,
            Comando::Continuar => Comando::Continuar,
        });
    }
    Ok(Bloco { comandos })
}

fn resolver_expressao(expr: &Expressao, ctx: &mut ContextoResolucao) -> Result<Expressao, String> {
    Ok(match expr {
        Expressao::Literal(l) => Expressao::Literal(l.clone()),
        Expressao::Identificador(n) => {
            if eh_local(n, ctx) {
                Expressao::Identificador(n.clone())
            } else if let Some((mangled, lit)) = ctx.simbolos.get(n) {
                match lit {
                    Some(l) => Expressao::Literal(l.clone()),
                    None => Expressao::Identificador(mangled.clone()),
                }
            } else {
                Expressao::Identificador(n.clone())
            }
        }
        Expressao::CaminhoModulo { modulo, simbolo } =>
            resolver_caminho_modulo(modulo, simbolo, ctx)?,
        Expressao::Fechamento { parametros, retorno, corpo, assincrono } => Expressao::Fechamento {
            // Lambda (v0.21.0): resolve o corpo (capturas são variáveis
            // locais — o carregador de módulos não as altera).
            parametros: parametros.clone(),
            retorno: retorno.clone(),
            corpo: resolver_bloco(corpo, ctx)?,
            assincrono: *assincrono,
        },
        Expressao::Spawn { nome, argumentos } => Expressao::Spawn {
            // spawn nome(args): o nome passa pela resolução de símbolos —
            // funções são mangled por módulo ("@m<hash>.nome"); o nome
            // literal é mantido só para diagnóstico posterior (o type
            // checker reporta "função não encontrada para spawn").
            nome: match ctx.simbolos.get(nome) {
                Some((mangled, _)) => mangled.clone(),
                None => nome.clone(),
            },
            argumentos: argumentos.iter()
                .map(|a| resolver_expressao(a, ctx))
                .collect::<Result<Vec<_>, _>>()?,
        },
        Expressao::Metodo { objeto, metodo, argumentos } => {
            // `modulo::funcao(...)` ou `modulo.funcao(...)`: acesso qualificado
            // a um módulo (não é chamada de método com `self`).
            if let Expressao::Identificador(ns) = objeto.as_ref() {
                if let Some(prefixo) = ctx.namespaces.get(ns) {
                    let dep = ctx.por_prefixo.get(prefixo)
                        .ok_or_else(|| format!("módulo '{}' não carregado", ns))?;
                    let mangled = dep.exporta.get(metodo).ok_or_else(|| {
                        if dep.privados.contains(metodo) {
                            format!("símbolo '{}' não é público no módulo '{}' (em '{}')", metodo, ns, ctx.origem)
                        } else {
                            format!("símbolo '{}' não encontrado no módulo '{}' (em '{}')", metodo, ns, ctx.origem)
                        }
                    })?.clone();
                    let mut args = Vec::with_capacity(argumentos.len());
                    for a in argumentos {
                        args.push(resolver_expressao(a, ctx)?);
                    }
                    return Ok(Expressao::Chamada {
                        funcao: Box::new(Expressao::Identificador(mangled)),
                        argumentos: args,
                    });
                }
                // Fallback de built-in com namespace (`fs::fn(args)` →
                // entrada "fs.fn" na tabela genérica). Variável local tem
                // precedência: chamadas de método sobre variáveis (mesmo
                // que com nome de "namespace") não são interceptadas.
                if !eh_local(ns, ctx) {
                    let nome_builtin = builtins::chave_namespace(ns, metodo);
                    if builtins::buscar(&nome_builtin).is_some() {
                        let mut args = Vec::with_capacity(argumentos.len());
                        for a in argumentos {
                            args.push(resolver_expressao(a, ctx)?);
                        }
                        return Ok(Expressao::Chamada {
                            funcao: Box::new(Expressao::Identificador(nome_builtin)),
                            argumentos: args,
                        });
                    }
                }
            }
            Expressao::Metodo {
                objeto: Box::new(resolver_expressao(objeto, ctx)?),
                metodo: metodo.clone(),
                argumentos: argumentos.iter()
                    .map(|a| resolver_expressao(a, ctx))
                    .collect::<Result<Vec<_>, _>>()?,
            }
        }
        Expressao::Campo { objeto, campo } => {
            if let Expressao::Identificador(ns) = objeto.as_ref() {
                if let Some(prefixo) = ctx.namespaces.get(ns) {
                    let dep = ctx.por_prefixo.get(prefixo)
                        .ok_or_else(|| format!("módulo '{}' não carregado", ns))?;
                    let mangled = dep.exporta.get(campo).ok_or_else(|| {
                        format!("símbolo '{}' não encontrado no módulo '{}' (em '{}')", campo, ns, ctx.origem)
                    })?;
                    if let Some(lit) = dep.constantes_lit.get(campo) {
                        return Ok(Expressao::Literal(lit.clone()));
                    }
                    return Ok(Expressao::Identificador(mangled.clone()));
                }
            }
            Expressao::Campo {
                objeto: Box::new(resolver_expressao(objeto, ctx)?),
                campo: campo.clone(),
            }
        }
        Expressao::Chamada { funcao, argumentos } => Expressao::Chamada {
            funcao: Box::new(resolver_expressao(funcao, ctx)?),
            argumentos: argumentos.iter()
                .map(|a| resolver_expressao(a, ctx))
                .collect::<Result<Vec<_>, _>>()?,
        },
        Expressao::Binario { esquerda, operador, direita } => Expressao::Binario {
            esquerda: Box::new(resolver_expressao(esquerda, ctx)?),
            operador: *operador,
            direita: Box::new(resolver_expressao(direita, ctx)?),
        },
        Expressao::Unario { operador, operando } => Expressao::Unario {
            operador: *operador,
            operando: Box::new(resolver_expressao(operando, ctx)?),
        },
        Expressao::If { condicao, entao, senao } => Expressao::If {
            condicao: Box::new(resolver_expressao(condicao, ctx)?),
            entao: resolver_bloco(entao, ctx)?,
            senao: senao.as_ref().map(|b| resolver_bloco(b, ctx)).transpose()?,
        },
        Expressao::Match { expressao, ramos } => {
            let expressao = Box::new(resolver_expressao(expressao, ctx)?);
            let mut ramos_res = Vec::new();
            for r in ramos {
                ctx.locais.push(HashSet::new());
                coletar_pattern(&r.padrao, ctx);
                let corpo = resolver_expressao(&r.corpo, ctx)?;
                ctx.locais.pop();
                ramos_res.push(RamoMatch { padrao: r.padrao.clone(), corpo });
            }
            Expressao::Match { expressao, ramos: ramos_res }
        }
        Expressao::Try { bloco, tratamentos, senao } => {
            let bloco = resolver_bloco(bloco, ctx)?;
            let mut trat_res = Vec::new();
            for (p, b) in tratamentos {
                ctx.locais.push(HashSet::new());
                coletar_pattern(p, ctx);
                let b = resolver_bloco(b, ctx)?;
                ctx.locais.pop();
                trat_res.push((p.clone(), b));
            }
            Expressao::Try {
                bloco,
                tratamentos: trat_res,
                senao: senao.as_ref().map(|b| resolver_bloco(b, ctx)).transpose()?,
            }
        }
        Expressao::ConstrucaoEstrutura { nome, campos } => Expressao::ConstrucaoEstrutura {
            nome: ctx.tipos.get(nome).cloned().unwrap_or_else(|| nome.clone()),
            campos: campos.iter()
                .map(|(n, v)| Ok((n.clone(), resolver_expressao(v, ctx)?)))
                .collect::<Result<Vec<_>, String>>()?,
        },
        Expressao::ConstrucaoArray { elementos } => Expressao::ConstrucaoArray {
            elementos: elementos.iter()
                .map(|e| resolver_expressao(e, ctx))
                .collect::<Result<Vec<_>, _>>()?,
        },
        Expressao::ArrayRepetido { elemento, tamanho } => Expressao::ArrayRepetido {
            elemento: Box::new(resolver_expressao(elemento, ctx)?),
            tamanho: Box::new(resolver_expressao(tamanho, ctx)?),
        },
        Expressao::ConstrucaoEnum { enum_nome, variacao, argumentos } =>
            Expressao::ConstrucaoEnum {
                enum_nome: ctx.tipos.get(enum_nome).cloned().unwrap_or_else(|| enum_nome.clone()),
                variacao: variacao.clone(),
                argumentos: argumentos.iter()
                    .map(|a| resolver_expressao(a, ctx))
                    .collect::<Result<Vec<_>, _>>()?,
            },
        Expressao::Bloco(b) => Expressao::Bloco(resolver_bloco(b, ctx)?),
        Expressao::Atribuicao { alvo, valor } => Expressao::Atribuicao {
            alvo: alvo.clone(),
            valor: Box::new(resolver_expressao(valor, ctx)?),
        },
        Expressao::AtribuicaoComposta { operador, alvo, valor } => Expressao::AtribuicaoComposta {
            operador: *operador,
            alvo: alvo.clone(),
            valor: Box::new(resolver_expressao(valor, ctx)?),
        },
        Expressao::Indexacao { objeto, indice } => Expressao::Indexacao {
            objeto: Box::new(resolver_expressao(objeto, ctx)?),
            indice: Box::new(resolver_expressao(indice, ctx)?),
        },
        Expressao::PropagarErro(inner) =>
            Expressao::PropagarErro(Box::new(resolver_expressao(inner, ctx)?)),
        Expressao::Esperar(inner) =>
            Expressao::Esperar(Box::new(resolver_expressao(inner, ctx)?)),
        Expressao::EnviarCanal(inner) =>
            Expressao::EnviarCanal(Box::new(resolver_expressao(inner, ctx)?)),
        Expressao::ReceberCanal(inner) =>
            Expressao::ReceberCanal(Box::new(resolver_expressao(inner, ctx)?)),
        Expressao::Retorno { valor } => Expressao::Retorno {
            valor: valor.as_ref().map(|v| resolver_expressao(v, ctx).map(Box::new)).transpose()?,
        },
    })
}

fn coletar_pattern(p: &Pattern, ctx: &mut ContextoResolucao) {
    match p {
        Pattern::Identificador(n) => {
            if let Some(escopo) = ctx.locais.last_mut() {
                escopo.insert(n.clone());
            }
        }
        Pattern::Tupla(ps) => for p in ps { coletar_pattern(p, ctx); },
        Pattern::ConstrutorEnum { argumentos, .. } => for p in argumentos { coletar_pattern(p, ctx); },
        Pattern::Literal(_) | Pattern::Curinga => {}
    }
}

/// Codificação curta de literais para o cabeçalho textual do cache.
fn codificar_literal_curto(lit: &Literal) -> String {
    match lit {
        Literal::Inteiro(n) => format!("i{}", n),
        Literal::Flutuante(f) => format!("f{:x}", f.to_bits()),
        Literal::Caractere(c) => format!("c{:x}", *c as u32),
        Literal::Texto(s) => format!("s{}", s.chars().map(|c| format!("{:x},", c as u32)).collect::<String>()),
        Literal::Booleano(b) => if *b { "b1".to_string() } else { "b0".to_string() },
        Literal::Nulo => "n".to_string(),
    }
}

fn decodificar_literal_curto(s: &str) -> Option<Literal> {
    let (tag, val) = s.split_at(1);
    match tag {
        "i" => Some(Literal::Inteiro(val.parse().ok()?)),
        "f" => Some(Literal::Flutuante(f64::from_bits(u64::from_str_radix(val, 16).ok()?))),
        "c" => Some(Literal::Caractere(char::from_u32(u32::from_str_radix(val, 16).ok()?)?)),
        "s" => {
            let mut texto = String::new();
            for parte in val.split(',') {
                if parte.is_empty() { continue; }
                texto.push(char::from_u32(u32::from_str_radix(parte, 16).ok()?)?);
            }
            Some(Literal::Texto(texto))
        }
        "b" => Some(Literal::Booleano(val == "1")),
        "n" => Some(Literal::Nulo),
        _ => None,
    }
}

/// Carrega o arquivo de entrada e todas as suas dependências, produzindo a AST
/// achatada e o fingerprint do grafo de módulos.
pub fn carregar_programa(arquivo_entrada: &Path, opcoes: &OpcoesCache) -> Result<Programa, String> {
    let mut carregador = Carregador::novo(arquivo_entrada, opcoes.usar_cache);
    carregador.carregar(arquivo_entrada, true)?;

    // Ordem topológica determinística: dependências antes dos dependentes.
    let mut ordem: Vec<PathBuf> = Vec::new();
    let mut visitados: HashSet<PathBuf> = HashSet::new();
    fn visitar(
        caminho: &Path,
        carregador: &Carregador,
        ordem: &mut Vec<PathBuf>,
        visitados: &mut HashSet<PathBuf>,
    ) {
        if !visitados.insert(caminho.to_path_buf()) {
            return;
        }
        if let Some(t) = carregador.modulos.get(caminho) {
            let mut deps: Vec<&String> = t.imports.iter().map(|(r, _)| r).collect();
            deps.sort();
            for dep_rel in deps {
                let dep_caminho = resolver_caminho(
                    dep_rel,
                    caminho.parent().unwrap_or(&carregador.raiz),
                    &carregador.raiz,
                ).expect("dependência validada no carregamento");
                visitar(&dep_caminho, carregador, ordem, visitados);
            }
        }
        ordem.push(caminho.to_path_buf());
    }
    let entrada_canonica = arquivo_entrada.canonicalize().unwrap_or_else(|_| arquivo_entrada.to_path_buf());
    visitar(&entrada_canonica, &carregador, &mut ordem, &mut visitados);

    let mut declaracoes = Vec::new();
    let mut modulos = Vec::new();
    let mut dados_fingerprint = String::from(VERSAO_COMPILADOR);
    for caminho in &ordem {
        if let Some(t) = carregador.modulos.get(caminho) {
            declaracoes.extend(t.declaracoes.iter().cloned());
            let mut exporta: Vec<String> = t.exporta.keys().cloned().collect();
            exporta.sort();
            modulos.push(InfoModulo {
                relativo: t.relativo.clone(),
                hash: t.hash,
                pacote: t.pacote.clone(),
                prefixo: t.prefixo.clone(),
                exporta,
            });
            dados_fingerprint.push_str(&format!("|{}:{}", t.relativo, t.hash));
        }
    }

    Ok(Programa {
        declaracoes,
        modulos,
        recompilados: carregador.recompilados,
        em_cache: carregador.em_cache,
        fingerprint: fnv1a(dados_fingerprint.as_bytes()),
    })
}

/// Verifica se um artefato já compilado corresponde ao fingerprint atual.
pub fn artefato_valido(saida: &Path, fingerprint: u64, alvo: &str) -> bool {
    if !saida.is_file() {
        return false;
    }
    let metadados = saida.with_extension(format!(
        "{}.fibcache",
        saida.extension().and_then(|e| e.to_str()).unwrap_or("bin")
    ));
    let conteudo = match fs::read_to_string(&metadados) {
        Ok(c) => c,
        Err(_) => return false,
    };
    let linhas: Vec<&str> = conteudo.lines().collect();
    linhas.len() >= 3
        && linhas[0] == VERSAO_CACHE
        && linhas[1] == VERSAO_COMPILADOR
        && linhas[2] == format!("{}:{}", alvo, fingerprint)
}

/// Grava os metadados de cache junto ao artefato compilado.
pub fn marcar_artefato(saida: &Path, fingerprint: u64, alvo: &str) {
    let metadados = saida.with_extension(format!(
        "{}.fibcache",
        saida.extension().and_then(|e| e.to_str()).unwrap_or("bin")
    ));
    let conteudo = format!(
        "{}\n{}\n{}:{}\n",
        VERSAO_CACHE, VERSAO_COMPILADOR, alvo, fingerprint
    );
    let _ = fs::write(metadados, conteudo);
}
