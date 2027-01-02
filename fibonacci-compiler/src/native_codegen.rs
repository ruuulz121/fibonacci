//! Gerador de código nativo x86_64 para fibonacci (v0.5.3).
//!
//! Emite binários ELF64 para Linux x86_64 sem ferramentas externas:
//! - Programas sem funções `extern "C"`: ELF executável estático e
//!   autocontido, usando apenas syscalls Linux diretas (sem libc).
//! - Programas com funções `extern "C"`: ELF executável dinâmico com
//!   `.interp`, `.dynsym`/`.dynstr`, `.hash`, `.rela.dyn` (`R_X86_64_GLOB_DAT`),
//!   `.got` e stubs PLT; o carregador dinâmico do Linux resolve os símbolos
//!   em `libc.so.6`.
//!
//! Todos os binários incluem seções `.symtab`/`.strtab`/`.shstrtab` e tabela
//! de cabeçalhos de seção. O ponto de entrada é `_start`, que chama `main` e
//! encerra o processo via syscall `exit(60)` com o valor retornado por `main`.
//!
//! Subconjunto da linguagem suportado no código nativo nesta versão:
//! funções, parâmetros e variáveis locais escalares (inteiros, floats, bool,
//! char, string e ponteiros FFI), aritmética/comparações/lógica, `if/else`,
//! atribuições, `return`, chamadas internas, `print`/`println` e chamadas FFI.
//! Structs, enums, arrays, canais, closures e globais não são suportados.

use crate::ast::*;
use crate::builtins;
use crate::native_asm::{Cond, Emissor, Fixup, Reg};
use std::collections::{HashMap, HashSet};
use std::fs;

use crate::native_backend::FormatoObjeto;

const BASE_VA: u64 = 0x400000;
const PAGE_SIZE: usize = 0x1000;

const REGS_ARG_GPR: [Reg; 6] = [Reg::Rdi, Reg::Rsi, Reg::Rdx, Reg::Rcx, Reg::R8, Reg::R9];

/// Categoria de valor usada pelo gerador nativo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Categoria {
    Inteiro,
    Booleano,
    Caractere,
    Flutuante,
    Texto,
    Ponteiro,
    Unidade,
}

impl Categoria {
    fn eh_float(self) -> bool {
        matches!(self, Categoria::Flutuante)
    }
}

fn eh_tipo_byte(t: &Tipo) -> bool {
    matches!(
        t,
        Tipo::Primitivo(TipoPrimitivo::U8 | TipoPrimitivo::I8 | TipoPrimitivo::Char)
    )
}

/// Converte um tipo da linguagem na categoria interna do gerador nativo.
fn categoria_do_tipo(t: &Tipo) -> Result<Categoria, String> {
    match t {
        Tipo::Primitivo(p) => Ok(match p {
            TipoPrimitivo::I8
            | TipoPrimitivo::I16
            | TipoPrimitivo::I32
            | TipoPrimitivo::I64
            | TipoPrimitivo::U8
            | TipoPrimitivo::U16
            | TipoPrimitivo::U32
            | TipoPrimitivo::U64 => Categoria::Inteiro,
            TipoPrimitivo::F32 | TipoPrimitivo::F64 => Categoria::Flutuante,
            TipoPrimitivo::Bool => Categoria::Booleano,
            TipoPrimitivo::Char => Categoria::Caractere,
            TipoPrimitivo::String => Categoria::Texto,
            TipoPrimitivo::Nulo => Categoria::Ponteiro,
            TipoPrimitivo::Unidade => Categoria::Unidade,
        }),
        Tipo::Ponteiro(interno) => {
            if eh_tipo_byte(interno) {
                Ok(Categoria::Texto)
            } else {
                Ok(Categoria::Ponteiro)
            }
        }
        outro => Err(format!(
            "tipo {:?} não é suportado em código nativo (apenas escalares, strings e ponteiros)",
            outro
        )),
    }
}

/// Valor mágico gravado no frame de entrada do isolate (v0.24.0): quando
/// `_fib_error` anda pela cadeia de `rbp` e encontra esse valor no lugar do
/// rbp do chamador, o erro pertence a um isolate — é gravado no contexto do
/// isolate (status de erro) em vez de abortar o programa.
const MAGIC_ISO: u64 = 0xDEAD_BEEF_CAFE_F00D;

fn alinhar(v: usize, a: usize) -> usize {
    (v + a - 1) & !(a - 1)
}

fn desloc_slot(slot: usize) -> i32 {
    -((slot * 8) as i32)
}

#[derive(Debug, Clone)]
struct Assinatura {
    params: Vec<Tipo>,
    retorno: Tipo,
    variadica: bool,
    externa: bool,
    /// `async fn`: a chamada cria corotina + futuro e devolve o id do futuro.
    assincrona: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ExternoNativo {
    pub(crate) nome: String,
}

#[derive(Debug, Clone)]
struct VarLocal {
    slot: usize,
    categoria: Categoria,
    /// Quando a variável é uma instância de struct, o nome do tipo (para
    /// resolver offsets de campo em `obj.campo`).
    structa: Option<String>,
    /// Quando a variável guarda o futuro de uma chamada `async`, a categoria
    /// do valor final (para `await` saber carregar rax ou xmm0).
    futuro_cat: Option<Categoria>,
    /// O slot guarda um ponteiro de célula (heap): leituras/escritas
    /// atravessam a célula (variável capturada por closure — o valor é
    /// compartilhado com as closures).
    celula: bool,
    /// A variável guarda uma closure (chamada = chamada indireta com o
    /// objeto {código, env} no heap).
    eh_closure: bool,
    /// Categoria do valor de retorno desta closure (quando `eh_closure`).
    closure_ret: Option<Categoria>,
    /// Handle de isolate rastreado (v0.25.0 — join tipado): a variável
    /// guarda o identificador de um `spawn f(...)`; `join(h)` devolve o
    /// resultado com a categoria de retorno de `f` (None = não rastreado —
    /// join cai em Inteiro).
    isolate_ret: Option<Categoria>,
    /// A variável guarda uma closure ASYNC (v0.29.0): a chamada cria
    /// corrotina + futuro (o `await` desempacota), como `async fn` nomeada.
    closure_async: bool,
}

/// Closure com corpo de emissão diferida (v0.22.0 — nativo). O corpo é
/// emitido após todo o código de topo (a execução linear nunca pode cair
/// dentro dele; a entrada é só via chamada indireta).
struct FechamentoNativo {
    /// Rótulo do código do corpo (`<fechamento_N>`).
    rotulo: String,
    parametros: Vec<(String, Tipo)>,
    /// Capturas na ordem de criação: (nome, slot_origem, categoria,
    /// eh_closure, closure_ret). O layout do env espelha esta ordem
    /// (env[0] = contagem, env[8+i*8] = célula i — ponteiro de 8 bytes).
    captures: Vec<(String, usize, Categoria, bool, Option<Categoria>)>,
    /// Locais deste corpo capturados por closures aninhadas (promovidos a
    /// células no frame do corpo).
    promotion: HashSet<String>,
    corpo: Bloco,
    retorno: Option<Tipo>,
}

/// Contexto de um `try` ativo durante a compilação do seu bloco. Erros
/// levantados dentro do bloco saltam diretamente para `handler_label`
/// (unwinding em tempo de compilação, mesmo frame). Erros sem `try` ativo
/// no frame vão para `_fib_error`, que procura handlers nos frames
/// chamadores (unwinding entre frames) usando o `RegistroTry` abaixo.
#[derive(Debug, Clone)]
struct TryCtx {
    handler_label: String,
    /// Slot que recebe o ponteiro da mensagem de erro antes do salto.
    msg_slot: usize,
}

/// Entrada do registro global de blocos `try` (unwinding entre frames).
/// Cada bloco `try` compilado gera uma entrada: o intervalo de código
/// `[inicio, fim)` do bloco, o rótulo do handler e o offset (relativo a
/// `rbp`) do slot que recebe a mensagem. `_fib_error` percorre a cadeia
/// de `rbp` e, para o PC corrente (ou o endereço de retorno do chamador),
/// consulta este registro para encontrar o handler mais próximo.
#[derive(Debug, Clone)]
struct RegistroTry {
    inicio: String,
    fim: String,
    handler: String,
    msg_off: i64,
}

/// Gerador de código nativo x86_64 + empacotador ELF64 / Mach-O.
pub struct NativeCodegen {
    emissor: Emissor,
    rodata: Vec<u8>,
    strings: HashMap<String, usize>,
    dados: Vec<u8>,
    tamanho_bss: u64,
    funcoes: HashMap<String, Assinatura>,
    /// Layout de structs: nome -> [(campo, categoria)]; campo i fica no offset i*8.
    structs: HashMap<String, Vec<(String, Categoria)>>,
    /// Campos de struct com tipo `fn(...)` (v0.27.0): struct -> campo ->
    /// categoria de retorno da closure — `let c = p.f` propaga
    /// `eh_closure`/`closure_ret` para a chamada indireta.
    structs_closures: HashMap<String, HashMap<String, Categoria>>,
    externas: Vec<ExternoNativo>,
    externas_indice: HashMap<String, usize>,
    funcoes_definidas: Vec<String>,
    rotinas_auxiliares: Vec<String>,
    escopos: Vec<HashMap<String, VarLocal>>,
    slot_atual: usize,
    max_slots: usize,
    rotulo_retorno: String,
    cat_retorno: Categoria,
    rotulos_plt: HashMap<String, usize>,
    plt: Vec<u8>,
    finalizado: bool,
    formato: FormatoObjeto,
    /// Pilha de rótulos de laço para `break`/`continue`: (início, fim).
    pilha_lacos_nativos: Vec<(String, String)>,
    /// Pilha de `try` ativos (unwinding de erro em tempo de compilação).
    pilha_tries: Vec<TryCtx>,
    /// Registro global de blocos `try` (unwinding entre frames em runtime,
    /// via `_fib_error`): uma entrada por bloco compilado.
    registro_tries: Vec<RegistroTry>,
    /// Closures com corpo de emissão diferida (v0.22.0): o corpo é emitido
    /// após todo o código de topo.
    fechamentos_nativos: Vec<FechamentoNativo>,
    /// Contador de rótulos de corpo anônimo (`<fechamento_N>`).
    contador_fechamentos: usize,
    /// Corpos de isolate com emissão diferida (v0.24.0): um por site de
    /// `spawn` — `(rótulo, argumentos, zerar_resultado, ret_float)`, onde
    /// cada argumento é `(offset_no_ctx, eh_float, índice_do_registrador)`,
    /// `zerar_resultado` é verdadeiro quando o alvo retorna Unit (o join
    /// devolve 0) e `ret_float` quando o alvo retorna flutuante (o resultado
    /// é gravado a partir de xmm0 — bits em [ctx+40]). O corpo carrega os
    /// argumentos do contexto do isolate e chama a função alvo.
    spawns_pendentes: Vec<(String, Vec<(i64, bool, usize)>, bool, bool)>,
    /// Contador de rótulos de corpo de isolate (`_fib_corpo_iso_N`).
    contador_spawns: usize,
    /// Variáveis locais a promover a células no momento da declaração/entrada
    /// (capturadas por closures na função/lambda atual).
    locais_promover: HashSet<String>,
    /// Marcado quando algum erro é levantado sem `try` capturando (exige
    /// `_fib_abort` para encerrar o programa com a mensagem, como na VM).
    precisa_abort: bool,
    /// Marcado quando `array_empurrar` é usado (exige a rotina `_array_empurrar`).
    usou_array_empurrar: bool,
    /// Marcado quando a conversão de float para texto é usada (exige
    /// `_float_para_string` e `_frac_para_string`).
    usou_float_para_string: bool,
    /// Marcado quando `async`/`await` é usado (exige o runtime de corotinas).
    usou_async: bool,
    /// Marcado quando canais são usados (exige `_fib_canal_*`).
    usou_canais: bool,
    /// Marcado quando `spawn` é usado (exige os stubs de isolate e o
    /// registro de pilhas — v0.24.0).
    usou_spawn: bool,
    /// Base dos globais de corotinas/canais no BSS (alocada na primeira vez).
    bss_async_base: Option<usize>,
    /// Base do pool de corrotinas (v0.30.0): fila global com lock, tabela de
    /// futuros do main, contadores — globais COMPARTILHADOS entre threads
    /// (main + workers). Isolates seguem com estado local no bloco (r15).
    bss_pool_base: Option<usize>,
    /// Base dos globais do heap (bump allocator) no BSS.
    bss_heap_base: Option<usize>,
    /// Marcado quando o heap (_fib_alloc/_fib_calloc) é usado.
    usou_heap: bool,
}

impl NativeCodegen {
    pub fn novo() -> Self {
        Self::com_formato(FormatoObjeto::Elf64)
    }

    pub fn com_formato(formato: FormatoObjeto) -> Self {
        Self {
            emissor: Emissor::novo(),
            rodata: Vec::new(),
            strings: HashMap::new(),
            dados: Vec::new(),
            tamanho_bss: 0,
            funcoes: HashMap::new(),
            structs: HashMap::new(),
            structs_closures: HashMap::new(),
            externas: Vec::new(),
            externas_indice: HashMap::new(),
            funcoes_definidas: Vec::new(),
            rotinas_auxiliares: Vec::new(),
            escopos: Vec::new(),
            slot_atual: 0,
            max_slots: 0,
            rotulo_retorno: String::new(),
            cat_retorno: Categoria::Unidade,
            rotulos_plt: HashMap::new(),
            plt: Vec::new(),
            finalizado: false,
            formato,
            pilha_lacos_nativos: Vec::new(),
            pilha_tries: Vec::new(),
            registro_tries: Vec::new(),
            fechamentos_nativos: Vec::new(),
            spawns_pendentes: Vec::new(),
            contador_spawns: 0,
            contador_fechamentos: 0,
            locais_promover: HashSet::new(),
            precisa_abort: false,
            usou_array_empurrar: false,
            usou_float_para_string: false,
            usou_async: false,
            usou_canais: false,
            usou_spawn: false,
            bss_async_base: None,
            bss_pool_base: None,
            bss_heap_base: None,
            usou_heap: false,
        }
    }

    // --------- API pública ---------

    /// Retorna os bytes de código gerados no emissor.
    pub fn codigo_bytes(&self) -> &[u8] {
        &self.emissor.bytes
    }

    /// Retorna os rótulos do emissor.
    pub fn codigo_rotulos(&self) -> &HashMap<String, usize> {
        &self.emissor.rotulos
    }

    /// Retorna os fixups pendentes do emissor.
    pub fn codigo_fixups(&self) -> &[Fixup] {
        &self.emissor.fixups
    }

    /// Retorna os dados somente-leitura (rodata).
    pub fn rodata_bytes(&self) -> &[u8] {
        &self.rodata
    }

    /// Retorna os dados inicializados (.data).
    pub fn dados_bytes(&self) -> &[u8] {
        &self.dados
    }

    /// Retorna o tamanho do BSS não inicializado.
    pub fn tamanho_bss(&self) -> u64 {
        self.tamanho_bss
    }

    /// Retorna as declarações de funções externas.
    pub fn externas(&self) -> &[ExternoNativo] {
        &self.externas
    }

    /// Retorna os rótulos de stubs PLT.
    pub fn rotulos_plt(&self) -> &HashMap<String, usize> {
        &self.rotulos_plt
    }

    /// Retorna os bytes dos stubs PLT.
    pub fn plt_bytes(&self) -> &[u8] {
        &self.plt
    }

    /// Retorna as funções definidas.
    pub fn funcoes_definidas(&self) -> &[String] {
        &self.funcoes_definidas
    }

    /// Retorna as rotinas auxiliares.
    pub fn rotinas_auxiliares(&self) -> &[String] {
        &self.rotinas_auxiliares
    }

    /// Verifica se o gerador foi finalizado.
    pub fn esta_finalizado(&self) -> bool {
        self.finalizado
    }

    /// Compila todas as declarações de nível superior e finaliza o módulo
    /// (rotinas nativas, `_start` e stubs PLT).
    pub fn compilar_programa(
        &mut self,
        formato: FormatoObjeto,
        declaracoes: &[Declaracao],
    ) -> Result<(), String> {
        if self.finalizado {
            return Err("compilador nativo já foi finalizado".to_string());
        }
        self.formato = formato;

        // Pré-passagem: registra o layout de TODOS os structs antes das
        // assinaturas, para que uma função possa usar um struct declarado
        // depois dela como parâmetro/retorno.
        for decl in declaracoes {
            if let Declaracao::Estrutura { nome, campos, .. } = decl {
                self.registrar_struct(nome, campos)?;
            }
        }

        // Pré-varredura: se o programa tem funções async, prepara o runtime
        // de corotinas (a main precisa do fire-and-forget no epílogo).
        if declaracoes
            .iter()
            .any(|d| matches!(d, Declaracao::Funcao { assincrono: true, .. }))
        {
            self.usou_async = true;
            self.garantir_globais_async();
            self.garantir_heap();
            self.garantir_heap();
        }

        // Primeira passagem: assinaturas de funções internas e externas.
        for decl in declaracoes {
            match decl {
                Declaracao::Funcao { nome, assincrono, parametros, retorno, .. } => {
                    Self::validar_nome_funcao(nome)?;
                    let tipo_ret = retorno
                        .clone()
                        .unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
                    self.categoria_de_tipo(&tipo_ret)?;
                    for (_, t) in parametros {
                        self.categoria_de_tipo(t)?;
                    }
                    self.funcoes.insert(
                        nome.clone(),
                        Assinatura {
                            params: parametros.iter().map(|(_, t)| t.clone()).collect(),
                            retorno: tipo_ret,
                            variadica: false,
                            externa: false,
                            assincrona: *assincrono,
                        },
                    );
                }
                Declaracao::FuncaoExterna {
                    nome,
                    biblioteca,
                    parametros,
                    retorno,
                    variadica,
                } => {
                    if biblioteca != "C" {
                        return Err(format!(
                            "biblioteca externa '{}' não suportada no código nativo; use extern \"C\"",
                            biblioteca
                        ));
                    }
                    let tipo_ret = retorno
                        .clone()
                        .unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
                    categoria_do_tipo(&tipo_ret)?;
                    for (_, t) in parametros {
                        categoria_do_tipo(t)?;
                    }
                    if !self.externas_indice.contains_key(nome) {
                        let idx = self.externas.len();
                        self.externas.push(ExternoNativo { nome: nome.clone() });
                        self.externas_indice.insert(nome.clone(), idx);
                    }
                    self.funcoes.insert(
                        nome.clone(),
                        Assinatura {
                            params: parametros.iter().map(|(_, t)| t.clone()).collect(),
                            retorno: tipo_ret,
                            variadica: *variadica,
                            externa: true,
                            assincrona: false,
                        },
                    );
                }
                Declaracao::Constante { nome, valor, .. } => {
                    // Constantes com valor literal são inlinadas pelo carregador
                    // de módulos; não ocupam slot de memória no backend nativo.
                    if !matches!(valor, Expressao::Literal(_)) {
                        return Err(format!(
                            "constante '{}' com valor não literal não é suportada em código nativo",
                            nome
                        ));
                    }
                }
                Declaracao::VariavelGlobal { nome, .. } => {
                    return Err(format!(
                        "declaração global '{}' não é suportada em código nativo (v0.5.3)",
                        nome
                    ));
                }
                Declaracao::Estrutura { nome, campos, .. } => {
                    self.registrar_struct(nome, campos)?;
                }
                Declaracao::Impl { tipo_alvo, metodos, .. } => {
                    // Métodos de `impl` são funções com nome "Tipo.metodo";
                    // `self` é tipado com o próprio tipo alvo.
                    for m in metodos {
                        let nome_fn = format!("{}.{}", tipo_alvo, m.nome);
                        let tipo_ret = m
                            .retorno
                            .clone()
                            .unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
                        self.categoria_de_tipo(&tipo_ret)?;
                        for (n, t) in &m.parametros {
                            if n == "self" {
                                self.categoria_de_tipo(&Tipo::Nomeado(tipo_alvo.clone()))?;
                            } else {
                                self.categoria_de_tipo(t)?;
                            }
                        }
                        let params = m
                            .parametros
                            .iter()
                            .map(|(n, t)| {
                                let tt = if n == "self" {
                                    Tipo::Nomeado(tipo_alvo.clone())
                                } else {
                                    t.clone()
                                };
                                tt
                            })
                            .collect();
                        self.funcoes.insert(
                            nome_fn,
                            Assinatura {
                                params,
                                retorno: tipo_ret,
                                variadica: false,
                                externa: false,
                                assincrona: false,
                            },
                        );
                    }
                }
                Declaracao::Importacao { .. }
                | Declaracao::Enumeracao { .. }
                | Declaracao::TipoAlias { .. }
                | Declaracao::Trait { .. } => {
                    // Sem efeito no código nativo; tipos não escalares falham
                    // ao ser usados em assinaturas/expressões.
                }
            }
        }

        let tem_main = self
            .funcoes
            .get("main")
            .map(|a| !a.externa)
            .unwrap_or(false);
        if !tem_main {
            return Err("função 'main' não encontrada para o ponto de entrada".to_string());
        }

        // No macOS, adiciona declarações externas para write e exit,
        // usadas pelas rotinas auxiliares em vez de syscalls diretas.
        if self.formato == FormatoObjeto::Macho64 {
            if !self.externas_indice.contains_key("write") {
                let idx = self.externas.len();
                self.externas.push(ExternoNativo {
                    nome: "write".to_string(),
                });
                self.externas_indice.insert("write".to_string(), idx);
                self.funcoes.insert(
                    "write".to_string(),
                    Assinatura {
                        params: vec![
                            Tipo::Primitivo(TipoPrimitivo::I32),
                            Tipo::Ponteiro(Box::new(Tipo::Primitivo(TipoPrimitivo::U8))),
                            Tipo::Primitivo(TipoPrimitivo::I64),
                        ],
                        retorno: Tipo::Primitivo(TipoPrimitivo::I32),
                        variadica: false,
                        externa: true,
                        assincrona: false,
                    },
                );
            }
            if !self.externas_indice.contains_key("exit") {
                let idx = self.externas.len();
                self.externas.push(ExternoNativo {
                    nome: "exit".to_string(),
                });
                self.externas_indice.insert("exit".to_string(), idx);
                self.funcoes.insert(
                    "exit".to_string(),
                    Assinatura {
                        params: vec![Tipo::Primitivo(TipoPrimitivo::I32)],
                        retorno: Tipo::Primitivo(TipoPrimitivo::Nulo),
                        variadica: false,
                        externa: true,
                        assincrona: false,
                    },
                );
            }
        }

        // Segunda passagem: compila o corpo das funções internas e dos métodos
        // de `impl` (nome "Tipo.metodo", `self` como primeiro parâmetro).
        for decl in declaracoes {
            match decl {
                Declaracao::Funcao { nome, parametros, corpo, retorno, .. } => {
                    if self.funcoes_definidas.iter().any(|n| n == nome) {
                        return Err(format!("função '{}' declarada mais de uma vez", nome));
                    }
                    self.compilar_funcao(nome, parametros, corpo, retorno.as_ref())?;
                }
                Declaracao::Impl { tipo_alvo, metodos, .. } => {
                    for m in metodos {
                        let nome_fn = format!("{}.{}", tipo_alvo, m.nome);
                        let mut parametros = m.parametros.clone();
                        for p in parametros.iter_mut() {
                            if p.0 == "self" {
                                p.1 = Tipo::Nomeado(tipo_alvo.clone());
                            }
                        }
                        self.compilar_funcao(&nome_fn, &parametros, &m.corpo, m.retorno.as_ref())?;
                    }
                }
                _ => {}
            }
        }

        // Corpos diferidos de closures (v0.22.0): emitidos após todo o
        // código de topo (a execução linear nunca cai num corpo de lambda —
        // a entrada é só via chamada indireta). Closures aninhadas são
        // registradas durante a emissão do corpo externo — processa em loop.
        while !self.fechamentos_nativos.is_empty() {
            let pend = self.fechamentos_nativos.remove(0);
            self.emitir_fechamento_corpo(&pend)?;
        }

        // Corpos de isolate diferidos (v0.24.0): emitidos após o código de
        // topo — a execução linear nunca cai num corpo (entrada só via
        // chamada indireta a partir do stub de entrada do isolate).
        while !self.spawns_pendentes.is_empty() {
            let pend = self.spawns_pendentes.remove(0);
            self.emitir_corpo_iso(&pend);
        }

        self.finalizar()
    }

    /// Registra o layout do struct: cada campo ocupa 8 bytes na ordem de
    /// declaração (offset = índice * 8). Campos `fn(...)` são registrados em
    /// `structs_closures` (categoria de retorno da closure — v0.27.0). Usa
    /// `categoria_de_tipo` (Funcao/Canal → Ponteiro), não a versão estrita.
    fn registrar_struct(
        &mut self,
        nome: &str,
        campos: &[(String, Tipo)],
    ) -> Result<(), String> {
        let mut layout = Vec::with_capacity(campos.len());
        for (campo, tipo) in campos {
            let cat = self.categoria_de_tipo(tipo)?;
            layout.push((campo.clone(), cat));
            if let Tipo::Funcao(_, ret) = tipo {
                let cat_ret =
                    self.categoria_de_tipo(ret).unwrap_or(Categoria::Unidade);
                self.structs_closures
                    .entry(nome.to_string())
                    .or_default()
                    .insert(campo.clone(), cat_ret);
            }
        }
        self.structs.insert(nome.to_string(), layout);
        Ok(())
    }

    fn validar_nome_funcao(nome: &str) -> Result<(), String> {
        const RESERVADOS: &[&str] = &[
            "_start",
            "_print_int",
            "_print_string",
            "_print_char",
            "_print_bool",
            "_print_float",
            "_print_newline",
            "_sys_write",
            "_sys_read",
            "_sys_exit",
            "_sys_open",
            "_sys_close",
            "_sys_mmap",
            "_sys_munmap",
        ];
        if nome.starts_with("__") || RESERVADOS.contains(&nome) {
            return Err(format!("nome de função reservado no código nativo: '{}'", nome));
        }
        Ok(())
    }

    /// Emite rotinas de apoio, `_start` e stubs PLT; deve ser chamado uma vez.
    pub fn finalizar(&mut self) -> Result<(), String> {
        if self.finalizado {
            return Ok(());
        }
        if !self.funcoes_definidas.iter().any(|n| n == "main") {
            return Err("função 'main' não compilada".to_string());
        }

        // O backend PE (Windows) ainda não tem tabela de imports nem
        // syscalls: o heap (bump/mmap) não existe lá. Erro claro em vez de
        // binário quebrado em runtime (mesma política do `dormir`).
        if self.usou_heap && self.formato == FormatoObjeto::Pe64 {
            return Err(
                "alocação de memória (arrays, structs, concatenação, async) \
                 não suportada no alvo Windows ainda — compile para Linux \
                 (ELF estático) ou macOS (Mach-O)"
                    .to_string(),
            );
        }

        if self.formato == FormatoObjeto::Macho64 {
            // No macOS, o ponto de entrada é `main` via LC_UNIXTHREAD,
            // não _start. As rotinas auxiliares chamam funções externas
            // (write, exit) em vez de fazer syscalls diretas.
            self.emitir_rotinas_auxiliares_macos();
        } else {
            self.emitir_rotinas_auxiliares();
            self.emitir_start();
        }

        // Reserva mínima em .data/.bss para que o segmento RW tenha tamanho
        // diferente de zero mesmo em programas sem dados (evita um PT_LOAD
        // com filesz/memsz nulos, que alguns carregadores rejeitam).
        if self.dados.is_empty() {
            self.dados.resize(8, 0);
        }
        if self.tamanho_bss == 0 {
            self.tamanho_bss = 8;
        }

        // Stubs PLT (16 bytes cada): `jmp qword ptr [rip + disp32]` + nops.
        self.rotulos_plt.clear();
        self.plt.clear();
        for (i, ext) in self.externas.iter().enumerate() {
            self.rotulos_plt
                .insert(format!("__plt_{}", ext.nome), i * 16);
            self.plt.extend_from_slice(&[0xFF, 0x25, 0, 0, 0, 0]);
            for _ in 0..10 {
                self.plt.push(0x90);
            }
        }

        self.finalizado = true;
        Ok(())
    }

    /// Retorna o tamanho atual do código de máquina em bytes.
    pub fn obter_tamanho_codigo(&self) -> usize {
        self.emissor.len()
    }

    // --------- Compilação de funções e comandos ---------

    fn compilar_funcao(
        &mut self,
        nome: &str,
        parametros: &[(String, Tipo)],
        corpo: &Bloco,
        retorno: Option<&Tipo>,
    ) -> Result<(), String> {
        let tipo_ret = retorno
            .cloned()
            .unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
        let cat_ret = self.categoria_de_tipo(&tipo_ret)?;
        let rotulo_ret = format!("__ret_{}", nome);

        self.emissor.rotulo(nome);
        self.funcoes_definidas.push(nome.to_string());

        // Prólogo: push rbp; mov rbp, rsp; sub rsp, <frame> (frame corrigido depois).
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x81, 0xEC]);
        let pos_frame = self.emissor.len();
        self.emissor.u32_le(0);

        // v0.26.0: r15 = base do estado de escalonamento do main (BSS). Os
        // isolates reassinalam r15 no stub de entrada (bloco próprio) — as
        // rotinas do escalonador acessam estado por [r15 + offset] (filas,
        // futuros, contextos). Feito em main porque o LC_MAIN do Mach-O
        // salta direto para cá (não há wrapper _start); no ELF o _start
        // chama main antes de qualquer código de usuário.
        if nome == "main" {
            self.garantir_globais_async();
            self.emitir_global(Reg::R15, 0);
            // v0.30.0: r12 = 0 — sentinela "não sou corrotina" (await/recv
            // a usam para distinguir main de corrotina; corrotinas têm
            // r12 = próprio quadro via troca de contexto — callee-saved).
            self.emissor.xor_reg_reg(Reg::R12, Reg::R12);
            // v0.30.0 Etapa 2: sobe os workers do pool antes do corpo —
            // corotinas fire-and-forget rodam em paralelo com a main. Sem
            // async o stub é um `ret` (custo nulo).
            self.emissor.call_alvo("_fib_pool_start");
        }

        self.escopos.clear();
        self.escopos.push(HashMap::new());
        self.slot_atual = 0;
        self.max_slots = 0;
        self.rotulo_retorno = rotulo_ret.clone();
        self.cat_retorno = cat_ret;

        // Análise de capturas de closures (v0.22.0): nomes livres de
        // lambdas no corpo que são declarados nesta função (params/lets)
        // viram células (captura por referência, compartilhada com as
        // closures). Scanner compartilhado com o compilador de bytecode.
        let mut declared_fn: HashSet<String> =
            parametros.iter().map(|(n, _)| n.clone()).collect();
        crate::capturas::coletar_declaracoes_local(corpo, &mut declared_fn);
        let mut free_fn: Vec<String> = Vec::new();
        crate::capturas::coletar_livres_bloco(corpo, &declared_fn, &mut free_fn);
        self.locais_promover = free_fn
            .iter()
            .filter(|n| declared_fn.contains(*n))
            .cloned()
            .collect();

        // Copia parâmetros dos registradores da ABI para slots locais.
        let mut ig = 0usize;
        let mut ix = 0usize;
        let mut param_slots: Vec<usize> = Vec::new();
        for (nome_param, tipo_param) in parametros {
            let cat = self.categoria_de_tipo(tipo_param)?;
            let slot = self.novo_slot();
            param_slots.push(slot);
            if cat.eh_float() {
                if ix >= 8 {
                    return Err(format!(
                        "função '{}': parâmetro '{}' excede o limite de 8 parâmetros flutuantes em registradores",
                        nome, nome_param
                    ));
                }
                if matches!(tipo_param, Tipo::Primitivo(TipoPrimitivo::F32)) {
                    // O chamador passa f32 em XMM; convertemos para f64 interno.
                    self.emissor.cvtss2sd(ix as u8, ix as u8);
                }
                self.emissor.movsd_mem_xmm(Reg::Rbp, desloc_slot(slot), ix as u8);
                ix += 1;
            } else {
                if ig >= 6 {
                    return Err(format!(
                        "função '{}': parâmetro '{}' excede o limite de 6 parâmetros inteiros em registradores",
                        nome, nome_param
                    ));
                }
                self.emissor
                    .mov_mem_reg(Reg::Rbp, desloc_slot(slot), REGS_ARG_GPR[ig]);
                ig += 1;
            }
            // Parâmetro de struct carrega o tipo, para `obj.campo` resolver o offset.
            let structa_param = match tipo_param {
                Tipo::Nomeado(n) if self.structs.contains_key(n) => Some(n.clone()),
                _ => None,
            };
            // Parâmetro capturado por closure vira célula (promoção após a
            // cópia); parâmetro de tipo `fn(...)` guarda closure.
            let celula_param = self.locais_promover.contains(nome_param);
            let (eh_closure, closure_ret) = match tipo_param {
                Tipo::Funcao(_, ret) => (true, self.categoria_de_tipo(ret).ok()),
                _ => (false, None),
            };
            self.escopos.last_mut().unwrap().insert(
                nome_param.clone(),
                VarLocal {
                    slot,
                    categoria: cat,
                    structa: structa_param,
                    futuro_cat: None,
                    celula: celula_param,
                    eh_closure,
                    closure_ret,
                    closure_async: false,
                    isolate_ret: None,
                },
            );
        }

        // Parâmetros capturados: promovidos a célula (o valor já está no
        // slot — alocar clobbers registradores, então só depois da cópia).
        for (i, (nome_param, tipo_param)) in parametros.iter().enumerate() {
            if self.locais_promover.contains(nome_param) {
                let cat = self.categoria_de_tipo(tipo_param)?;
                self.emitir_promover_parametro(param_slots[i], cat);
            }
        }

        self.compilar_bloco(corpo)?;

        // Retorno padrão caso o corpo não termine em `return`.
        if self.cat_retorno.eh_float() {
            self.emissor.xorpd(0, 0);
        } else {
            self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
        }
        self.emissor.rotulo(&rotulo_ret);
        // Fire-and-forget: no fim da main, executa as corotinas pendentes.
        if nome == "main" && self.usou_async {
            self.emissor.push(Reg::Rax);
            self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x08]); // sub rsp, 8 (alinhamento)
            self.emissor.call_alvo("_fib_aguardar_todas");
            self.emissor.add_reg_imm32(Reg::Rsp, 8);
            self.emissor.pop(Reg::Rax);
        }
        if matches!(tipo_ret, Tipo::Primitivo(TipoPrimitivo::F32)) {
            // Convenção interna usa f64 em XMM; na saída converte para f32
            // (o chamador faz cvtss2sd ao receber o retorno).
            self.emissor.cvtsd2ss(0, 0);
        }
        self.emissor.leave();
        self.emissor.ret();

        // Corrige o tamanho do frame com base no pico de slots usados (múltiplo
        // de 16 para manter o alinhamento da ABI antes de chamadas).
        let frame = alinhar(self.max_slots * 8, 16) as u32;
        let frame_bytes = frame.to_le_bytes();
        for (i, b) in frame_bytes.iter().enumerate() {
            self.emissor.bytes[pos_frame + i] = *b;
        }
        Ok(())
    }

    // --------- Closures (v0.22.0 — nativo) ---------

    /// Compila um lambda (fechamento): analisa as capturas (scanner
    /// compartilhado), aloca o bloco de env `{n, célula0, ...}` e o objeto
    /// de closure `{código, env}` no heap (`_fib_alloc`) e enfileira o corpo
    /// para emissão diferida. O resultado é o ponteiro da closure
    /// (`Categoria::Ponteiro`).
    fn compilar_fechamento_nativo(
        &mut self,
        parametros: &[(String, Tipo)],
        retorno: Option<&Tipo>,
        corpo: &Bloco,
    ) -> Result<Categoria, String> {
        if self.formato == FormatoObjeto::Pe64 {
            return Err("closures não suportados no alvo Windows ainda".to_string());
        }
        self.garantir_heap();

        // Análise de capturas (scanner compartilhado com o bytecode).
        let mut declared: HashSet<String> =
            parametros.iter().map(|(n, _)| n.clone()).collect();
        crate::capturas::coletar_declaracoes_local(corpo, &mut declared);
        let mut free: Vec<String> = Vec::new();
        crate::capturas::coletar_livres_bloco(corpo, &declared, &mut free);

        // Capturas: nomes livres resolvidos no escopo atual (variável mais
        // próxima). Os slots de destino no corpo seguem a ordem de criação
        // (o env espelha a ordem) — o sítio de criação só precisa do slot
        // de ORIGEM (de onde lê o ponteiro da célula).
        let mut captures: Vec<(String, usize, Categoria, bool, Option<Categoria>)> =
            Vec::new();
        for nome in &free {
            if let Some(var) = self.resolver_variavel(nome) {
                captures.push((
                    nome.clone(),
                    var.slot,
                    var.categoria,
                    var.eh_closure,
                    var.closure_ret,
                ));
            }
        }

        // Promoção dos locais deste corpo capturados por closures aninhadas.
        let promotion: HashSet<String> = free
            .iter()
            .filter(|n| declared.contains(*n))
            .cloned()
            .collect();

        // Rótulo do corpo (diferido).
        self.contador_fechamentos += 1;
        let rotulo = format!("<fechamento_{}>", self.contador_fechamentos);

        let marca = self.slot_atual;
        // Bloco de env: {n, célula0, ...} — só quando há capturas.
        let mut slot_env: Option<usize> = None;
        if !captures.is_empty() {
            let k = captures.len();
            self.emissor.mov_reg_imm32(Reg::Rdi, (8 * (1 + k)) as u32);
            self.emissor.call_alvo("_fib_alloc"); // rax = env
            self.emissor.mov_reg_imm32(Reg::Rcx, k as u32);
            self.emissor.mov_mem_reg(Reg::Rax, 0, Reg::Rcx); // env[0] = k
            slot_env = Some(self.novo_slot());
            let se = slot_env.unwrap();
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(se), Reg::Rax);
            for (i, (_, src, _, _, _)) in captures.iter().enumerate() {
                // rdx = [rbp + src] (ponteiro da célula); [env + 8 + i*8] = rdx
                self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, desloc_slot(*src));
                self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(se));
                self.emissor.mov_mem_reg(Reg::Rax, (8 + i * 8) as i32, Reg::Rdx);
            }
        }

        // Objeto de closure: {código, env} — 16 bytes no heap.
        self.emissor.mov_reg_imm32(Reg::Rdi, 16);
        self.emissor.call_alvo("_fib_alloc"); // rax = closure
        self.emitir_endereco_rotulo(Reg::Rcx, &rotulo);
        self.emissor.mov_mem_reg(Reg::Rax, 0, Reg::Rcx); // [closure] = código
        match slot_env {
            Some(se) => {
                self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, desloc_slot(se));
                self.emissor.mov_mem_reg(Reg::Rax, 8, Reg::Rcx); // [closure+8] = env
            }
            None => {
                self.emissor.xor_reg_reg(Reg::Rcx, Reg::Rcx);
                self.emissor.mov_mem_reg(Reg::Rax, 8, Reg::Rcx); // env = NULL
            }
        }
        self.slot_atual = marca;

        // Corpo diferido.
        self.fechamentos_nativos.push(FechamentoNativo {
            rotulo,
            parametros: parametros.to_vec(),
            captures,
            promotion,
            corpo: corpo.clone(),
            retorno: retorno.cloned(),
        });
        Ok(Categoria::Ponteiro)
    }

    /// Chamada de closure a partir de variável local (v0.22.0): a variável
    /// pode guardar o objeto numa célula (closure capturada — dereência
    /// extra). Copia o ponteiro para um slot temporário e usa o helper
    /// compartilhado.
    fn compilar_chamada_closure(
        &mut self,
        nome: &str,
        var: &VarLocal,
        args: &[Expressao],
    ) -> Result<Categoria, String> {
        let marca = self.slot_atual;
        let slot_tmp = self.novo_slot();
        self.emissor.mov_reg_mem(Reg::R11, Reg::Rbp, desloc_slot(var.slot));
        if var.celula {
            self.emissor.mov_reg_mem(Reg::R11, Reg::R11, 0);
        }
        self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_tmp), Reg::R11);
        let cat_ret = var.closure_ret.unwrap_or(Categoria::Inteiro);
        self.emitir_chamada_closure_slot(nome, slot_tmp, args, cat_ret)?;
        self.slot_atual = marca;
        Ok(cat_ret)
    }

    /// v0.29.0: chamada de closure ASYNC — cria corrotina + futuro (como a
    /// `async fn` nomeada): os argumentos passam pelos slots para os
    /// registradores da ABI; código/env saem do objeto closure
    /// ({código, env} no heap — env em G_FN_ENV, restaurado em r10 pelo
    /// trampolim). Devolve o id do futuro (Inteiro) — o `await` desempacota
    /// o valor. Closure async que flui por parâmetro/expressão (sem
    /// rastreamento estático) cai no caminho síncrono — o corpo roda na
    /// hora (documentado).
    fn compilar_chamada_closure_async(
        &mut self,
        nome: &str,
        var: &VarLocal,
        args: &[Expressao],
    ) -> Result<Categoria, String> {
        self.usou_async = true;
        self.garantir_globais_async();
        self.garantir_heap();
        let marca = self.slot_atual;
        // Avalia os argumentos em slots temporários.
        let mut slots: Vec<usize> = Vec::with_capacity(args.len());
        let mut cats: Vec<Categoria> = Vec::with_capacity(args.len());
        for arg in args {
            let slot = self.novo_slot();
            let categoria = self.compilar_expressao(arg)?;
            self.armazenar_slot(slot, categoria);
            slots.push(slot);
            cats.push(categoria);
            self.slot_atual = slot + 1;
        }
        // Objeto closure → slot_tmp; código → G_FN_PEND; env → G_FN_ENV.
        let slot_tmp = self.novo_slot();
        self.emissor.mov_reg_mem(Reg::R11, Reg::Rbp, desloc_slot(var.slot));
        if var.celula {
            self.emissor.mov_reg_mem(Reg::R11, Reg::R11, 0);
        }
        self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_tmp), Reg::R11);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_tmp));
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rax, 0); // código
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rax, 8); // env
        self.emitir_sched(Reg::Rdi, Self::G_FN_PEND);
        self.emissor.mov_mem_reg(Reg::Rdi, 0, Reg::Rdx);
        self.emitir_sched(Reg::Rdi, Self::G_FN_ENV);
        self.emissor.mov_mem_reg(Reg::Rdi, 0, Reg::Rcx);
        // Registradores da ABI (nova_corotina salva rdi..r9/xmm0-7 no frame).
        let mut ig = 0usize;
        let mut ix = 0usize;
        for i in 0..slots.len() {
            if cats[i].eh_float() {
                if ix >= 8 {
                    return Err(format!(
                        "chamada de closure async '{}': mais de 8 argumentos \
                         flutuantes não são suportados",
                        nome
                    ));
                }
                self.emissor.movsd_xmm_mem(ix as u8, Reg::Rbp, desloc_slot(slots[i]));
                ix += 1;
            } else {
                if ig >= 6 {
                    return Err(format!(
                        "chamada de closure async '{}': mais de 6 argumentos \
                         inteiros/ponteiro não são suportados",
                        nome
                    ));
                }
                self.emissor
                    .mov_reg_mem(REGS_ARG_GPR[ig], Reg::Rbp, desloc_slot(slots[i]));
                ig += 1;
            }
        }
        self.emissor.call_alvo("_fib_nova_corotina");
        self.slot_atual = marca;
        Ok(Categoria::Inteiro)
    }

    /// Chamada indireta de closure cujo objeto {código, env} está em
    /// `slot_closure` (ponteiro cru): avalia os argumentos em slots
    /// temporários (classificação por valor — o type checker já garantiu os
    /// tipos) e carrega os registradores da ABI System V — o env vai em r10
    /// (registrador livre da ABI; o corpo da closure o recebe lá).
    fn emitir_chamada_closure_slot(
        &mut self,
        nome: &str,
        slot_closure: usize,
        args: &[Expressao],
        cat_ret: Categoria,
    ) -> Result<Categoria, String> {
        let marca = self.slot_atual;
        let mut slots: Vec<usize> = Vec::with_capacity(args.len());
        let mut cats: Vec<Categoria> = Vec::with_capacity(args.len());
        for arg in args {
            let slot = self.novo_slot();
            let categoria = self.compilar_expressao(arg)?;
            self.armazenar_slot(slot, categoria);
            slots.push(slot);
            cats.push(categoria);
            // Locais de blocos internos já saíram de escopo; libera os slots.
            self.slot_atual = slot + 1;
        }
        self.emissor.mov_reg_mem(Reg::R11, Reg::Rbp, desloc_slot(slot_closure));
        self.emissor.mov_reg_mem(Reg::R10, Reg::R11, 8); // env
        self.emissor.mov_reg_mem(Reg::Rax, Reg::R11, 0); // código
        // Argumentos nos registradores da ABI (classificação por valor).
        let mut ig = 0usize;
        let mut ix = 0usize;
        for i in 0..slots.len() {
            if cats[i].eh_float() {
                if ix >= 8 {
                    return Err(format!(
                        "chamada de closure '{}': mais de 8 argumentos flutuantes não são suportados",
                        nome
                    ));
                }
                self.emissor.movsd_xmm_mem(ix as u8, Reg::Rbp, desloc_slot(slots[i]));
                ix += 1;
            } else {
                if ig >= 6 {
                    return Err(format!(
                        "chamada de closure '{}': mais de 6 argumentos inteiros/ponteiro não são suportados",
                        nome
                    ));
                }
                self.emissor
                    .mov_reg_mem(REGS_ARG_GPR[ig], Reg::Rbp, desloc_slot(slots[i]));
                ig += 1;
            }
        }
        self.emissor.call_reg(Reg::Rax);
        self.slot_atual = marca;
        Ok(cat_ret)
    }

    /// Emite o corpo diferido de uma closure: frame próprio com parâmetros
    /// (ABI), slot do env (r10, passado pelo chamador) e cópia das células
    /// capturadas para os slots de destino (registrados com `celula` — o
    /// slot guarda o ponteiro da célula compartilhada).
    fn emitir_fechamento_corpo(&mut self, pend: &FechamentoNativo) -> Result<(), String> {
        let tipo_ret = match &pend.retorno {
            Some(t) => t.clone(),
            // v0.28.0: closure sem anotação — infere a flutuância do
            // retorno (o `return` do corpo é conferido contra cat_retorno;
            // antes, retorno flutuante sem anotação falhava a conferência).
            None => match self
                .inferir_categoria_retorno(&pend.corpo, &pend.parametros)
            {
                Some(Categoria::Flutuante) => Tipo::Primitivo(TipoPrimitivo::F64),
                _ => Tipo::Primitivo(TipoPrimitivo::Unidade),
            },
        };
        let cat_ret = self.categoria_de_tipo(&tipo_ret)?;
        let rotulo_ret = format!("__ret{}", pend.rotulo);

        self.emissor.rotulo(&pend.rotulo);
        self.funcoes_definidas.push(pend.rotulo.clone());

        // Prólogo idêntico ao de compilar_funcao.
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x81, 0xEC]);
        let pos_frame = self.emissor.len();
        self.emissor.u32_le(0);

        // Estado fresco de função (corpos diferidos são emitidos após todo
        // o código de topo; closures aninhadas são enfileiradas durante a
        // emissão deste corpo e processadas em sequência).
        self.escopos.clear();
        self.escopos.push(HashMap::new());
        self.slot_atual = 0;
        self.max_slots = 0;
        self.rotulo_retorno = rotulo_ret.clone();
        self.cat_retorno = cat_ret;
        self.locais_promover = pend.promotion.clone();

        // Copia parâmetros dos registradores da ABI para slots.
        let mut ig = 0usize;
        let mut ix = 0usize;
        let mut param_slots: Vec<usize> = Vec::new();
        for (nome_param, tipo_param) in &pend.parametros {
            let cat = self.categoria_de_tipo(tipo_param)?;
            let slot = self.novo_slot();
            param_slots.push(slot);
            if cat.eh_float() {
                if ix >= 8 {
                    return Err(format!(
                        "closure: parâmetro '{}' excede o limite de 8 parâmetros flutuantes em registradores",
                        nome_param
                    ));
                }
                if matches!(tipo_param, Tipo::Primitivo(TipoPrimitivo::F32)) {
                    self.emissor.cvtss2sd(ix as u8, ix as u8);
                }
                self.emissor.movsd_mem_xmm(Reg::Rbp, desloc_slot(slot), ix as u8);
                ix += 1;
            } else {
                if ig >= 6 {
                    return Err(format!(
                        "closure: parâmetro '{}' excede o limite de 6 parâmetros inteiros em registradores",
                        nome_param
                    ));
                }
                self.emissor
                    .mov_mem_reg(Reg::Rbp, desloc_slot(slot), REGS_ARG_GPR[ig]);
                ig += 1;
            }
            let structa_param = match tipo_param {
                Tipo::Nomeado(n) if self.structs.contains_key(n) => Some(n.clone()),
                _ => None,
            };
            let celula_param = pend.promotion.contains(nome_param);
            let (eh_closure, closure_ret) = match tipo_param {
                Tipo::Funcao(_, ret) => (true, self.categoria_de_tipo(ret).ok()),
                _ => (false, None),
            };
            self.escopos.last_mut().unwrap().insert(
                nome_param.clone(),
                VarLocal {
                    slot,
                    categoria: cat,
                    structa: structa_param,
                    futuro_cat: None,
                    celula: celula_param,
                    eh_closure,
                    closure_ret,
                    closure_async: false,
                    isolate_ret: None,
                },
            );
        }

        // Parâmetros capturados: promovidos a célula (valor já no slot).
        for (i, (nome_param, tipo_param)) in pend.parametros.iter().enumerate() {
            if pend.promotion.contains(nome_param) {
                let cat = self.categoria_de_tipo(tipo_param)?;
                self.emitir_promover_parametro(param_slots[i], cat);
            }
        }

        // env (r10, passado pelo chamador) → slot; cópia das células
        // capturadas para os slots de destino (ordem = ordem de criação).
        let slot_env = self.novo_slot();
        self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_env), Reg::R10);
        for (i, (nome, _src, cat, eh_closure, closure_ret)) in
            pend.captures.iter().enumerate()
        {
            let dest = self.novo_slot();
            // rcx = [env + 8 + i*8] (ponteiro da célula)
            self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, desloc_slot(slot_env));
            self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, (8 + i * 8) as i32);
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(dest), Reg::Rcx);
            self.escopos.last_mut().unwrap().insert(
                nome.clone(),
                VarLocal {
                    slot: dest,
                    categoria: *cat,
                    structa: None,
                    futuro_cat: None,
                    celula: true,
                    eh_closure: *eh_closure,
                    closure_ret: *closure_ret,
                    closure_async: false,
                    isolate_ret: None,
                },
            );
        }

        self.compilar_bloco(&pend.corpo)?;

        // Retorno padrão (closures nunca são `main` — sem fire-and-forget).
        if self.cat_retorno.eh_float() {
            self.emissor.xorpd(0, 0);
        } else {
            self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
        }
        self.emissor.rotulo(&rotulo_ret);
        if matches!(tipo_ret, Tipo::Primitivo(TipoPrimitivo::F32)) {
            self.emissor.cvtsd2ss(0, 0);
        }
        self.emissor.leave();
        self.emissor.ret();

        // Corrige o tamanho do frame (múltiplo de 16, como em compilar_funcao).
        let frame = alinhar(self.max_slots * 8, 16) as u32;
        let frame_bytes = frame.to_le_bytes();
        for (i, b) in frame_bytes.iter().enumerate() {
            self.emissor.bytes[pos_frame + i] = *b;
        }
        Ok(())
    }

    fn novo_slot(&mut self) -> usize {
        self.slot_atual += 1;
        if self.slot_atual > self.max_slots {
            self.max_slots = self.slot_atual;
        }
        self.slot_atual
    }

    fn compilar_bloco(&mut self, bloco: &Bloco) -> Result<Categoria, String> {
        self.escopos.push(HashMap::new());
        let mut categoria = Categoria::Unidade;
        if bloco.comandos.is_empty() {
            self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
        } else {
            for comando in &bloco.comandos {
                categoria = self.compilar_comando(comando)?;
            }
        }
        self.escopos.pop();
        Ok(categoria)
    }

    fn compilar_comando(&mut self, cmd: &Comando) -> Result<Categoria, String> {
        match cmd {
            Comando::DeclaracaoLocal { nome, tipo, valor, .. } => {
                let slot = self.novo_slot();
                // v0.27.0: recursão via closure — variável capturada
                // declarada com literal de closure é PRÉ-REGISTRADA (como
                // célula) antes do inicializador: o corpo diferido resolve a
                // autorreferência com os metadados certos (slot, eh_closure,
                // closure_ret). A célula começa vazia (0) e recebe o valor
                // via write-through depois do inicializador.
                if self.locais_promover.contains(nome)
                    && matches!(valor, Expressao::Fechamento { .. })
                {
                    self.garantir_heap();
                    let (eh_closure, closure_ret) =
                        match self.info_closure_de_valor(valor) {
                            Some(c) => (true, c),
                            None => (false, None),
                        };
                    // v0.29.0: closure async (recursão/promoção).
                    let closure_async =
                        matches!(valor, Expressao::Fechamento { assincrono: true, .. });
                    let cat_pre = match tipo {
                        Some(t) => self.categoria_de_tipo(t)?,
                        None => Categoria::Ponteiro, // objeto closure
                    };
                    self.emissor.mov_reg_imm32(Reg::Rdi, 8);
                    self.emissor.call_alvo("_fib_alloc"); // rax = célula
                    self.emissor.mov_mem_imm32(Reg::Rax, 0, 0); // célula = 0 (vazia)
                    self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot), Reg::Rax);
                    self.escopos
                        .last_mut()
                        .ok_or_else(|| "escopo local ausente".to_string())?
                        .insert(
                            nome.clone(),
                            VarLocal {
                                slot,
                                categoria: cat_pre,
                                structa: None,
                                futuro_cat: None,
                                celula: true,
                                eh_closure,
                                closure_ret,
                                closure_async,
                                isolate_ret: None,
                            },
                        );
                    let categoria = self.compilar_expressao(valor)?;
                    if let Some(t) = tipo {
                        let esperada = self.categoria_de_tipo(t)?;
                        if esperada.eh_float() != categoria.eh_float() {
                            return Err(format!(
                                "declaração local '{}': tipo {:?} incompatível com o valor gerado",
                                nome, t
                            ));
                        }
                    }
                    self.armazenar_slot_cel(slot, cat_pre);
                    self.slot_atual = slot; // libera os slots temporários
                    return Ok(cat_pre);
                }
                let categoria = self.compilar_expressao(valor)?;
                // Detecta o tipo de struct (da anotação ou da construção).
                let mut structa: Option<String> = None;
                if let Some(Tipo::Nomeado(n)) = tipo {
                    if self.structs.contains_key(n) {
                        structa = Some(n.clone());
                    }
                }
                if structa.is_none() {
                    if let Expressao::ConstrucaoEstrutura { nome: n, .. } = valor {
                        if self.structs.contains_key(n) {
                            structa = Some(n.clone());
                        }
                    }
                }
                // Se o valor é uma chamada `async`, a variável guarda um futuro:
                // registra a categoria do valor final para o `await`
                // (v0.29.0: inclusive closure async — closure_ret do alvo).
                let futuro_cat = match valor {
                    Expressao::Chamada { funcao, .. } => match funcao.as_ref() {
                        Expressao::Identificador(n) => {
                            self.funcoes.get(n).filter(|a| a.assincrona).and_then(|a| {
                                self.categoria_de_tipo(&a.retorno).ok()
                            }).or_else(|| {
                                self.resolver_variavel(n).and_then(|v| {
                                    if v.eh_closure && v.closure_async {
                                        v.closure_ret
                                    } else {
                                        None
                                    }
                                })
                            })
                        }
                        _ => None,
                    },
                    _ => None,
                };
                let categoria_final = if structa.is_some() {
                    Categoria::Ponteiro
                } else if let Some(t) = tipo {
                    let esperada = self.categoria_de_tipo(t)?;
                    if esperada.eh_float() != categoria.eh_float() {
                        return Err(format!(
                            "declaração local '{}': tipo {:?} incompatível com o valor gerado",
                            nome, t
                        ));
                    }
                    esperada
                } else {
                    categoria
                };
                // Info de closure do valor (propagada à nova variável).
                let (eh_closure, closure_ret) = match self.info_closure_de_valor(valor) {
                    Some(c) => (true, c),
                    None => (false, None),
                }
;
                // v0.29.0: closure async — a chamada cria corrotina + futuro
                // (o `await` desempacota o valor); literal ou propagação de
                // outra variável já rastreada.
                let closure_async = match valor {
                    Expressao::Fechamento { assincrono, .. } => *assincrono,
                    Expressao::Identificador(v) => self
                        .resolver_variavel(v)
                        .map(|vl| vl.closure_async)
                        .unwrap_or(false),
                    _ => false,
                };
                // v0.25.0: handle de isolate rastreado (join tipado) —
                // `let h = spawn f()` registra a categoria de retorno do
                // alvo; `let h2 = h` propaga o rastreamento.
                let isolate_ret = match valor {
                    Expressao::Spawn { nome: alvo_fn, .. } => self
                        .funcoes
                        .get(alvo_fn)
                        .and_then(|a| self.categoria_de_tipo(&a.retorno).ok()),
                    Expressao::Identificador(v) => {
                        self.resolver_variavel(v).and_then(|vl| vl.isolate_ret)
                    }
                    _ => None,
                };
                if self.locais_promover.contains(nome) {
                    // Variável capturada por closure: o slot guarda uma
                    // célula (heap) — leituras/escritas atravessam a célula;
                    // closures capturam o ponteiro da célula (compartilham
                    // estado — padrão contador).
                    self.garantir_heap();
                    // Valor temporariamente em slot (alocar clobbers rax).
                    let slot_tmp = self.novo_slot();
                    self.armazenar_slot(slot_tmp, categoria_final);
                    self.emissor.mov_reg_imm32(Reg::Rdi, 8);
                    self.emissor.call_alvo("_fib_alloc"); // rax = célula
                    if categoria_final.eh_float() {
                        self.emissor.movsd_xmm_mem(0, Reg::Rbp, desloc_slot(slot_tmp));
                        self.emissor.movsd_mem_xmm(Reg::Rax, 0, 0);
                    } else {
                        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, desloc_slot(slot_tmp));
                        self.emissor.mov_mem_reg(Reg::Rax, 0, Reg::Rdx);
                    }
                    self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot), Reg::Rax);
                    self.slot_atual = slot; // libera o slot temporário
                    self.escopos
                        .last_mut()
                        .ok_or_else(|| "escopo local ausente".to_string())?
                        .insert(
                            nome.clone(),
                            VarLocal {
                                slot,
                                categoria: categoria_final,
                                structa,
                                futuro_cat,
                                celula: true,
                                eh_closure,
                                closure_ret,
                                closure_async,
                                isolate_ret,
                            },
                        );
                } else {
                    self.armazenar_slot(slot, categoria_final);
                    self.escopos
                        .last_mut()
                        .ok_or_else(|| "escopo local ausente".to_string())?
                        .insert(
                            nome.clone(),
                            VarLocal {
                                slot,
                                categoria: categoria_final,
                                structa,
                                futuro_cat,
                                celula: false,
                                eh_closure,
                                closure_ret,
                                closure_async,
                                isolate_ret,
                            },
                        );
                }
                Ok(categoria_final)
            }
            Comando::Expressao(expr) => self.compilar_expressao(expr),
            Comando::While { condicao, corpo } => {
                let rot_inicio = self.emissor.rotulo_unico("loop_while_inicio");
                let rot_fim = self.emissor.rotulo_unico("loop_while_fim");
                self.emissor.rotulo(&rot_inicio);
                // A condição é REAVALIADA a cada iteração (bug histórico:
                // compilada uma única vez antes do label, o loop voltava ao
                // `test rax` reusando o resultado velho — corrompido pelo
                // corpo — e laços com condição mutável giravam para sempre).
                let cat_cond = self.compilar_expressao(condicao)?;
                if !cat_cond.eh_float() && cat_cond != Categoria::Booleano {
                    return Err("condição do 'while' deve ser booleana ou numérica".to_string());
                }
                // Testa se a condição é zero (falso).
                self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
                // PuloSeFalso: se condição falsa (zero), sai do loop.
                self.emissor.jcc_alvo(Cond::E, &rot_fim);
                // Registra o laço para `break` (vai ao fim) e `continue` (volta ao início).
                self.pilha_lacos_nativos.push((rot_inicio.clone(), rot_fim.clone()));
                self.compilar_bloco(corpo)?;
                self.pilha_lacos_nativos.pop();
                // Pulo de volta para o início.
                self.emissor.jmp_alvo(&rot_inicio);
                self.emissor.rotulo(&rot_fim);
                Ok(Categoria::Unidade)
            }
            Comando::Loop { corpo } => {
                let rot_inicio = self.emissor.rotulo_unico("loop_inicio");
                let rot_fim = self.emissor.rotulo_unico("loop_fim");
                self.emissor.rotulo(&rot_inicio);
                // Registra o laço para `break`/`continue`.
                self.pilha_lacos_nativos.push((rot_inicio.clone(), rot_fim.clone()));
                self.compilar_bloco(corpo)?;
                self.pilha_lacos_nativos.pop();
                // Pulo de volta para o início (loop infinito).
                self.emissor.jmp_alvo(&rot_inicio);
                self.emissor.rotulo(&rot_fim);
                Ok(Categoria::Unidade)
            }
            Comando::Quebra => {
                let (_, rot_fim) = self
                    .pilha_lacos_nativos
                    .last()
                    .ok_or_else(|| "'break' fora de laço 'while'/'loop'".to_string())?
                    .clone();
                self.emissor.jmp_alvo(&rot_fim);
                Ok(Categoria::Unidade)
            }
            Comando::Continuar => {
                let (rot_inicio, _) = self
                    .pilha_lacos_nativos
                    .last()
                    .ok_or_else(|| "'continue' fora de laço 'while'/'loop'".to_string())?
                    .clone();
                self.emissor.jmp_alvo(&rot_inicio);
                Ok(Categoria::Unidade)
            }
        }
    }

    fn resolver_variavel(&self, nome: &str) -> Option<VarLocal> {
        for escopo in self.escopos.iter().rev() {
            if let Some(v) = escopo.get(nome) {
                return Some(v.clone());
            }
        }
        None
    }

    fn armazenar_slot(&mut self, slot: usize, categoria: Categoria) {
        if categoria.eh_float() {
            self.emissor.movsd_mem_xmm(Reg::Rbp, desloc_slot(slot), 0);
        } else {
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot), Reg::Rax);
        }
    }

    fn carregar_slot(&mut self, slot: usize, categoria: Categoria) {
        if categoria.eh_float() {
            self.emissor.movsd_xmm_mem(0, Reg::Rbp, desloc_slot(slot));
        } else {
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot));
        }
    }

    /// Leitura de slot que guarda célula (variável capturada): o slot tem o
    /// ponteiro da célula; o valor mora dentro dela.
    fn carregar_slot_cel(&mut self, slot: usize, categoria: Categoria) {
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot)); // rax = célula
        if categoria.eh_float() {
            self.emissor.movsd_xmm_mem(0, Reg::Rax, 0);
        } else {
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        }
    }

    /// Escrita write-through em slot-célula: o valor entra na célula (o slot
    /// continua guardando o ponteiro) — toda closure que a compartilha vê o
    /// novo valor (padrão contador).
    fn armazenar_slot_cel(&mut self, slot: usize, categoria: Categoria) {
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, desloc_slot(slot)); // rdx = célula
        if categoria.eh_float() {
            self.emissor.movsd_mem_xmm(Reg::Rdx, 0, 0);
        } else {
            self.emissor.mov_mem_reg(Reg::Rdx, 0, Reg::Rax);
        }
    }

    /// Promove um parâmetro a célula: aloca 8 bytes (`_fib_alloc`), guarda o
    /// valor do parâmetro (slot) dentro e faz o slot passar a guardar o
    /// ponteiro da célula. O valor já está no slot (cópia da ABI feita).
    fn emitir_promover_parametro(&mut self, slot: usize, categoria: Categoria) {
        self.garantir_heap();
        self.emissor.mov_reg_imm32(Reg::Rdi, 8);
        self.emissor.call_alvo("_fib_alloc"); // rax = célula
        if categoria.eh_float() {
            self.emissor.movsd_xmm_mem(0, Reg::Rbp, desloc_slot(slot));
            self.emissor.movsd_mem_xmm(Reg::Rax, 0, 0);
        } else {
            self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, desloc_slot(slot));
            self.emissor.mov_mem_reg(Reg::Rax, 0, Reg::Rdx);
        }
        self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot), Reg::Rax);
    }

    /// v0.28.0: infere a categoria de retorno de closure SEM anotação —
    /// espelho sintático dos pontos fixos do type checker (o nativo precisa
    /// da categoria nos sítios de chamada/impressão; a VM é dinâmica).
    /// `None` = sem retorno explícito ou não inferível.
    fn inferir_categoria_retorno(
        &self,
        corpo: &Bloco,
        parametros: &[(String, Tipo)],
    ) -> Option<Categoria> {
        let mut returns: Vec<&Expressao> = Vec::new();
        crate::capturas::coletar_returns_valor(corpo, &mut returns);
        if returns.is_empty() {
            return None;
        }
        let mut uniao: Option<Categoria> = None;
        for r in returns {
            let c = self.categoria_expr_sintatica(r, parametros)?;
            uniao = Some(match uniao {
                None => c,
                Some(u) if u == c => u,
                // int + float → float (promoção); resto em conflito → não
                // inferível (o programa deve anotar o tipo).
                Some(Categoria::Inteiro) | Some(Categoria::Flutuante)
                    if c == Categoria::Inteiro || c == Categoria::Flutuante =>
                {
                    Categoria::Flutuante
                }
                Some(_) => return None,
            });
        }
        uniao
    }

    /// Categoria de uma expressão de retorno, sintaticamente (v0.28.0):
    /// literais, operadores (promoção float; concatenação via texto;
    /// comparação/lógica → bool), identificadores (capturas rastreadas) e
    /// chamadas (assinatura anotada, closure ou — autochamada ainda não
    /// registrada — Inteiro conservador).
    fn categoria_expr_sintatica(
        &self,
        e: &Expressao,
        parametros: &[(String, Tipo)],
    ) -> Option<Categoria> {
        match e {
            Expressao::Literal(lit) => match lit {
                Literal::Inteiro(_) => Some(Categoria::Inteiro),
                Literal::Flutuante(_) => Some(Categoria::Flutuante),
                Literal::Booleano(_) => Some(Categoria::Booleano),
                Literal::Caractere(_) => Some(Categoria::Caractere),
                Literal::Texto(_) => Some(Categoria::Texto),
                _ => None,
            },
            Expressao::Binario { esquerda, operador, direita } => {
                use crate::ast::OperadorBinario::*;
                match operador {
                    Igual | Diferente | Menor | Maior | MenorIgual | MaiorIgual | E | Ou => {
                        Some(Categoria::Booleano)
                    }
                    Mais | Menos | Vezes | Divisao | Modulo => {
                        let a = self.categoria_expr_sintatica(esquerda, parametros);
                        let b = self.categoria_expr_sintatica(direita, parametros);
                        match (a, b) {
                            (Some(Categoria::Flutuante), _)
                            | (_, Some(Categoria::Flutuante)) => Some(Categoria::Flutuante),
                            (Some(Categoria::Texto), _)
                            | (_, Some(Categoria::Texto)) => Some(Categoria::Texto),
                            (Some(_), Some(_)) => Some(Categoria::Inteiro),
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }
            Expressao::Unario { operador, operando } => {
                use crate::ast::OperadorUnario::*;
                match operador {
                    Nao => Some(Categoria::Booleano),
                    Mais => self.categoria_expr_sintatica(operando, parametros),
                    Menos => {
                        let a = self.categoria_expr_sintatica(operando, parametros)?;
                        Some(if a == Categoria::Flutuante {
                            Categoria::Flutuante
                        } else {
                            Categoria::Inteiro
                        })
                    }
                    _ => None,
                }
            }
            Expressao::Identificador(n) => {
                // Parâmetro do próprio lambda (não está no escopo externo —
                // o corpo é diferido): tipo da assinatura.
                if let Some((_, t)) = parametros.iter().find(|(nome, _)| nome == n) {
                    return self.categoria_de_tipo(t).ok();
                }
                self.resolver_variavel(n).map(|v| v.categoria)
            }
            Expressao::Chamada { funcao, .. } => {
                if let Expressao::Identificador(n) = funcao.as_ref() {
                    if let Some(a) = self.funcoes.get(n) {
                        return self.categoria_de_tipo(&a.retorno).ok();
                    }
                    if let Some(v) = self.resolver_variavel(n) {
                        if v.eh_closure {
                            return Some(v.closure_ret.unwrap_or(Categoria::Inteiro));
                        }
                    }
                }
                // Chamada desconhecida (autochamada ainda não registrada no
                // momento da inferência): Inteiro conservador.
                Some(Categoria::Inteiro)
            }
            _ => None,
        }
    }

    /// Categoria do valor de retorno de uma closure guardada em `valor`
    /// (`Some` = a variável guarda closure). Cobre: literal de lambda
    /// (anotação ou inferência sintática — v0.28.0), cópia de variável-
    /// closure, chamada que retorna closure e campo de struct com tipo
    /// closure. Usada para propagar `eh_closure`/`closure_ret`.
    fn info_closure_de_valor(&self, valor: &Expressao) -> Option<Option<Categoria>> {
        match valor {
            Expressao::Fechamento { retorno, parametros, corpo, .. } => {
                let cat = match retorno {
                    Some(t) => self.categoria_de_tipo(t).ok(),
                    None => self.inferir_categoria_retorno(corpo, parametros),
                };
                Some(Some(cat.unwrap_or(Categoria::Unidade)))
            }
            Expressao::Identificador(n) => {
                self.resolver_variavel(n).and_then(|v| {
                    if v.eh_closure { Some(v.closure_ret) } else { None }
                })
            }
            Expressao::Chamada { funcao, .. } => match funcao.as_ref() {
                Expressao::Identificador(n) => {
                    // Chamada de função nomeada com retorno `fn(...)`.
                    if let Some(a) = self.funcoes.get(n) {
                        if let Tipo::Funcao(_, ret) = &a.retorno {
                            return Some(self.categoria_de_tipo(ret).ok());
                        }
                    }
                    // Chamada de closure (retorna o que a closure retorna).
                    self.resolver_variavel(n).and_then(|v| {
                        if v.eh_closure { Some(v.closure_ret) } else { None }
                    })
                }
                _ => None,
            },
            Expressao::Campo { objeto, campo } => {
                // Campo de struct com tipo closure (v0.27.0): `let c = p.f` —
                // resolve o struct do objeto (identificador) e a categoria
                // de retorno registrada no registro de structs.
                let n = match objeto.as_ref() {
                    Expressao::Identificador(n) => n.clone(),
                    _ => return None,
                };
                let var = self.resolver_variavel(&n)?;
                let tipo = var.structa?;
                self.structs_closures
                    .get(&tipo)?
                    .get(campo)
                    .map(|c| Some(*c))
            }
            _ => None,
        }
    }

    // --------- Expressões ---------

    fn compilar_expressao(&mut self, expr: &Expressao) -> Result<Categoria, String> {
        match expr {
            Expressao::Literal(lit) => self.carregar_literal(lit),
            Expressao::Identificador(nome) => {
                if let Some(var) = self.resolver_variavel(nome) {
                    if var.celula {
                        // Variável capturada: o slot guarda a célula — leitura
                        // transparente através dela.
                        self.carregar_slot_cel(var.slot, var.categoria);
                    } else {
                        self.carregar_slot(var.slot, var.categoria);
                    }
                    Ok(var.categoria)
                } else if self.funcoes.contains_key(nome) {
                    Err(format!(
                        "função '{}' só pode ser usada em chamada (funções como valor não são suportadas nativamente)",
                        nome
                    ))
                } else {
                    Err(format!("variável '{}' não declarada", nome))
                }
            }
            Expressao::Chamada { funcao, argumentos } => {
                match funcao.as_ref() {
                    Expressao::Identificador(n) => self.compilar_chamada(n, argumentos),
                    // v0.27.0: chamada via expressão — imediata
                    // `(fn(){...})()`, por índice `fs[0]()`, etc.: compila o
                    // callee para um slot temporário (objeto closure) e faz a
                    // chamada indireta. Tipo de retorno: literal de closure →
                    // anotação; outras expressões → Inteiro (fallback — a VM
                    // despacha dinamicamente em runtime).
                    outra => {
                        let marca = self.slot_atual;
                        let slot = self.novo_slot();
                        let cat_callee = self.compilar_expressao(outra)?;
                        if !matches!(cat_callee, Categoria::Ponteiro | Categoria::Inteiro) {
                            return Err(
                                "chamada via expressão: o callee não é uma closure".to_string(),
                            );
                        }
                        self.armazenar_slot(slot, cat_callee);
                        let cat_ret = match outra {
                            Expressao::Fechamento { retorno, .. } => {
                                let t = retorno.clone().map(|t| *t)
                                    .unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
                                self.categoria_de_tipo(&t).unwrap_or(Categoria::Inteiro)
                            }
                            _ => Categoria::Inteiro,
                        };
                        let cat = self.emitir_chamada_closure_slot(
                            "<expressão>", slot, argumentos, cat_ret,
                        )?;
                        self.slot_atual = marca;
                        Ok(cat)
                    }
                }
            }
            Expressao::Binario { esquerda, operador, direita } => {
                self.compilar_binario(esquerda, *operador, direita)
            }
            Expressao::Unario { operador, operando } => {
                if matches!(operador, OperadorUnario::Esperar) {
                    // `await expr` (operador unário) — mesma semântica.
                    return self.emitir_await(operando);
                }
                self.compilar_unario(*operador, operando)
            }
            Expressao::Atribuicao { alvo, valor } => {
                let var = self
                    .resolver_variavel(alvo)
                    .ok_or_else(|| format!("variável '{}' não declarada", alvo))?;
                let categoria = self.compilar_expressao(valor)?;
                if var.categoria.eh_float() != categoria.eh_float() {
                    return Err(format!(
                        "atribuição incompatível com '{}': tipos float/inteiro diferentes",
                        alvo
                    ));
                }
                if var.celula {
                    self.armazenar_slot_cel(var.slot, categoria);
                } else {
                    self.armazenar_slot(var.slot, categoria);
                }
                // Propagação de closure: `f = g` (g closure) marca f.
                if let Some(closure) = self.info_closure_de_valor(valor) {
                    if let Some(escopo) = self.escopos.last_mut() {
                        if let Some(v) = escopo.get_mut(alvo) {
                            v.eh_closure = true;
                            v.closure_ret = closure;
                        }
                    }
                }
                // v0.25.0: propagação de handle de isolate (join tipado):
                // `h = spawn f()` / `h2 = h` atualizam o rastreamento.
                let novo_iso = match &**valor {
                    Expressao::Spawn { nome: alvo_fn, .. } => self
                        .funcoes
                        .get(alvo_fn)
                        .and_then(|a| self.categoria_de_tipo(&a.retorno).ok()),
                    Expressao::Identificador(v) => {
                        self.resolver_variavel(v).and_then(|vl| vl.isolate_ret)
                    }
                    _ => None,
                };
                if let Some(iso) = novo_iso {
                    if let Some(escopo) = self.escopos.last_mut() {
                        if let Some(v) = escopo.get_mut(alvo) {
                            v.isolate_ret = Some(iso);
                        }
                    }
                }
                // v0.29.0: propagação de closure async.
                let novo_async = match &**valor {
                    Expressao::Fechamento { assincrono, .. } => *assincrono,
                    Expressao::Identificador(v) => self
                        .resolver_variavel(v)
                        .map(|vl| vl.closure_async)
                        .unwrap_or(false),
                    _ => false,
                };
                if novo_async {
                    if let Some(escopo) = self.escopos.last_mut() {
                        if let Some(v) = escopo.get_mut(alvo) {
                            v.closure_async = true;
                        }
                    }
                }
                Ok(var.categoria)
            }
            Expressao::AtribuicaoComposta { operador, alvo, valor } => {
                let var = self
                    .resolver_variavel(alvo)
                    .ok_or_else(|| format!("variável '{}' não declarada", alvo))?;
                let binario = Expressao::Binario {
                    esquerda: Box::new(Expressao::Identificador(alvo.clone())),
                    operador: *operador,
                    direita: valor.clone(),
                };
                let categoria = self.compilar_expressao(&binario)?;
                if var.categoria.eh_float() != categoria.eh_float() {
                    return Err(format!(
                        "atribuição composta incompatível com '{}': tipos float/inteiro diferentes",
                        alvo
                    ));
                }
                if var.celula {
                    self.armazenar_slot_cel(var.slot, categoria);
                } else {
                    self.armazenar_slot(var.slot, categoria);
                }
                Ok(var.categoria)
            }
            Expressao::If { condicao, entao, senao } => {
                self.compilar_if(condicao, entao, senao.as_ref())
            }
            Expressao::Match { expressao, ramos } => self.compilar_match(expressao, ramos),
            Expressao::Try { bloco, tratamentos, senao } => {
                self.compilar_try(bloco, tratamentos, senao)
            }
            Expressao::Esperar(inner) => self.emitir_await(inner),
            Expressao::PropagarErro(inner) => {
                let cat = self.compilar_expressao(inner)?;
                // `?`: Nulo é representado como ponteiro 0; levanta erro
                // capturável (mensagem idêntica à VM). Demais categorias passam.
                if cat == Categoria::Ponteiro {
                    let rot_ok = self.emissor.rotulo_unico("prop_ok");
                    self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
                    self.emissor.jcc_alvo(Cond::Ne, &rot_ok);
                    self.emitir_levantar_erro("valor nulo propagado com '?'");
                    self.emissor.rotulo(&rot_ok);
                }
                Ok(cat)
            }
            Expressao::Metodo { objeto, metodo, argumentos } => {
                // Dispatch estático de traits/impl: o receptor tem tipo de
                // struct conhecido (VarLocal.structa), então chamamos direto a
                // função "Tipo.metodo" com `self` como primeiro argumento —
                // semântica idêntica ao `ChamarMetodo` da VM (o tipo do struct
                // é sempre o estático; não há subtipagem na linguagem).
                let (nome_fn, structa_obj) = match objeto.as_ref() {
                    Expressao::Identificador(n) => {
                        let var = self
                            .resolver_variavel(n)
                            .ok_or_else(|| format!("variável '{}' não declarada", n))?;
                        let s = var.structa.clone().ok_or_else(|| {
                            format!(
                                "método '{}' chamado em '{}', que não é uma struct em código nativo",
                                metodo, n
                            )
                        })?;
                        (format!("{}.{}", s, metodo), Some(s))
                    }
                    _ => {
                        return Err(
                            "método sobre expressão composta não suportado em código nativo"
                                .to_string(),
                        )
                    }
                };
                if !self.funcoes.contains_key(&nome_fn) {
                    // v0.28.0: campo closure — `p.f()` onde `f: fn(...)` é
                    // CAMPO do struct: carrega o campo e faz a chamada
                    // indireta (sem `self`).
                    if let Some(s) = structa_obj {
                        if let Some(cat_ret) = self
                            .structs_closures
                            .get(&s)
                            .and_then(|fs| fs.get(metodo))
                            .copied()
                        {
                            let marca = self.slot_atual;
                            let slot = self.novo_slot();
                            let cat = self.compilar_campo(objeto, metodo)?;
                            if cat != Categoria::Ponteiro {
                                return Err(format!(
                                    "campo '{}' não é uma closure", metodo
                                ));
                            }
                            self.armazenar_slot(slot, cat);
                            let cat2 = self
                                .emitir_chamada_closure_slot(
                                    metodo, slot, argumentos, cat_ret,
                                )?;
                            self.slot_atual = marca;
                            return Ok(cat2);
                        }
                    }
                    return Err(format!(
                        "método '{}' não implementado para o tipo (nativo)",
                        metodo
                    ));
                }
                let mut args_com_self = Vec::with_capacity(argumentos.len() + 1);
                args_com_self.push((**objeto).clone());
                args_com_self.extend(argumentos.iter().cloned());
                self.compilar_chamada(&nome_fn, &args_com_self)
            }
            Expressao::ConstrucaoEstrutura { nome, campos } => {
                self.compilar_construcao_struct(nome, campos)
            }
            Expressao::Campo { objeto, campo } => self.compilar_campo(objeto, campo),
            Expressao::ConstrucaoArray { elementos } => self.compilar_construcao_array(elementos),
            Expressao::Indexacao { objeto, indice } => self.compilar_indexacao(objeto, indice),
            Expressao::Bloco(bloco) => self.compilar_bloco(bloco),
            Expressao::Retorno { valor } => {
                let categoria = if let Some(v) = valor {
                    let c = self.compilar_expressao(v)?;
                    if self.cat_retorno.eh_float() != c.eh_float() {
                        return Err("return com tipo incompatível com o retorno da função".to_string());
                    }
                    c
                } else {
                    if self.cat_retorno.eh_float() {
                        self.emissor.xorpd(0, 0);
                    } else {
                        self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
                    }
                    self.cat_retorno
                };
                let _ = categoria;
                self.emissor.jmp_alvo(&self.rotulo_retorno.clone());
                Ok(Categoria::Unidade)
            }
            Expressao::Fechamento { parametros, retorno, corpo, .. } => {
                self.compilar_fechamento_nativo(parametros, retorno.as_deref(), corpo)
            }
            Expressao::Spawn { nome, argumentos } => {
                self.compilar_spawn_nativo(nome, argumentos)
            }
            outra => Err(format!(
                "expressão não suportada em código nativo (v0.5.3): {:?}",
                outra
            )),
        }
    }

    fn carregar_literal(&mut self, lit: &Literal) -> Result<Categoria, String> {
        match lit {
            Literal::Inteiro(n) => {
                self.emissor.mov_reg_imm64(Reg::Rax, *n as u64);
                Ok(Categoria::Inteiro)
            }
            Literal::Flutuante(f) => {
                self.emissor.mov_reg_imm64(Reg::Rax, f.to_bits());
                self.emissor.movq_xmm_reg(0, Reg::Rax);
                Ok(Categoria::Flutuante)
            }
            Literal::Booleano(b) => {
                self.emissor.mov_reg_imm32(Reg::Rax, if *b { 1 } else { 0 });
                Ok(Categoria::Booleano)
            }
            Literal::Caractere(c) => {
                self.emissor.mov_reg_imm64(Reg::Rax, *c as u64);
                Ok(Categoria::Caractere)
            }
            Literal::Texto(s) => {
                self.emitir_string_ptr(Reg::Rax, s);
                Ok(Categoria::Texto)
            }
            Literal::Nulo => {
                self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
                Ok(Categoria::Ponteiro)
            }
        }
    }

    fn emitir_string_ptr(&mut self, reg: Reg, s: &str) {
        let offset = self.adicionar_string(s);
        let pos = self.emissor.mov_reg_imm64_placeholder(reg);
        self.emissor
            .fixups
            .push(Fixup::StringImm { pos, offset });
    }

    fn adicionar_string(&mut self, s: &str) -> usize {
        if let Some(off) = self.strings.get(s) {
            return *off;
        }
        let off = self.rodata.len();
        self.rodata.extend_from_slice(s.as_bytes());
        self.rodata.push(0);
        while self.rodata.len() % 8 != 0 {
            self.rodata.push(0);
        }
        self.strings.insert(s.to_string(), off);
        off
    }

    // --------- Chamadas e impressão ---------

    fn imprimir_valor(&mut self, categoria: Categoria) -> Result<(), String> {
        match categoria {
            Categoria::Flutuante => self.emissor.call_alvo("_print_float"),
            Categoria::Texto => {
                self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
                self.emissor.call_alvo("_print_string");
            }
            Categoria::Caractere => {
                self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
                self.emissor.call_alvo("_print_char");
            }
            Categoria::Booleano => {
                self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
                self.emissor.call_alvo("_print_bool");
            }
            Categoria::Inteiro | Categoria::Ponteiro => {
                self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
                self.emissor.call_alvo("_print_int");
            }
            Categoria::Unidade => {
                // v0.25.0: paridade com a VM — `print(Unit)` imprime "()"
                // (necessário p/ join tipado de isolate sem retorno).
                self.emitir_string_ptr(Reg::Rdi, "()");
                self.emissor.call_alvo("_print_string");
            }
        }
        Ok(())
    }

    fn compilar_chamada(&mut self, nome: &str, args: &[Expressao]) -> Result<Categoria, String> {
        // Built-ins de impressão: aceitam zero ou mais argumentos, como na VM.
        if nome == "print" || nome == "println" {
            for arg in args {
                let categoria = self.compilar_expressao(arg)?;
                self.imprimir_valor(categoria)?;
            }
            if nome == "println" {
                self.emissor.call_alvo("_print_newline");
            }
            self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
            return Ok(Categoria::Unidade);
        }

        // Built-in dormir(ms): pausa a execução (modelo cooperativo, igual à
        // VM — nanosleep com timespec em slots do frame).
        if nome == "dormir" {
            if args.len() != 1 {
                return Err("dormir espera 1 argumento".to_string());
            }
            if self.formato == FormatoObjeto::Pe64 {
                return Err(
                    "dormir não suportado no alvo Windows ainda".to_string(),
                );
            }
            if self.formato == FormatoObjeto::Macho64 {
                self.garantir_externo("nanosleep");
            }
            let marca = self.slot_atual;
            let slot_ms = self.novo_slot();
            let cat = self.compilar_expressao(&args[0])?;
            if cat.eh_float() {
                return Err("dormir espera milissegundos inteiros".to_string());
            }
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_ms), Reg::Rax);
            // tv_sec = ms / 1000
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_ms));
            self.emissor.mov_reg_imm64(Reg::R10, 1000);
            self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
            self.emissor.div_reg(Reg::R10);
            let slot_sec = self.novo_slot();
            let slot_nsec = self.novo_slot();
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_sec), Reg::Rax);
            // tv_nsec = (ms % 1000) * 1_000_000
            self.emissor.mov_reg_reg(Reg::Rax, Reg::Rdx);
            self.emissor.mov_reg_imm64(Reg::Rdx, 1_000_000);
            self.emissor.imul_reg_reg(Reg::Rax, Reg::Rdx);
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_nsec), Reg::Rax);
            // nanosleep(&timespec, NULL)
            self.emissor.lea(Reg::Rdi, Reg::Rbp, desloc_slot(slot_sec));
            self.emissor.xor_reg_reg(Reg::Rsi, Reg::Rsi);
            if self.formato == FormatoObjeto::Macho64 {
                self.emissor.call_alvo("__plt_nanosleep");
            } else {
                self.emissor.mov_reg_imm32(Reg::Rax, 35); // SYS_nanosleep
                self.emissor.syscall();
            }
            self.slot_atual = marca;
            return Ok(Categoria::Unidade);
        }

        // Built-in time.agora(): milissegundos desde o epoch
        // (gettimeofday: syscall 96 no Linux; libSystem via PLT no macOS —
        // syscall direta é bloqueada com SIGSYS). Primeiro built-in com
        // namespace: `time::agora` chega até aqui já resolvido pelo
        // carregador de módulos para o nome da tabela ("time.agora").
        if nome == "time.agora" {
            if args.len() != 0 {
                return Err("time.agora espera 0 argumentos".to_string());
            }
            if self.formato == FormatoObjeto::Pe64 {
                return Err(
                    "time.agora não suportado no alvo Windows ainda".to_string()
                );
            }
            if self.formato == FormatoObjeto::Macho64 {
                self.garantir_externo("gettimeofday");
            }
            let marca = self.slot_atual;
            // struct timeval { tv_sec: i64, tv_usec: i64 } em dois slots
            // adjacentes: a base é o SEGUNDO slot alocado (endereço mais
            // baixo), então tv_usec (base + 8) cai exatamente no primeiro —
            // ambos são scratch dedicado (não tocam slots vivos nem o rbp
            // salvo: base ≥ 2 sempre, pois slots contam a partir de 1).
            let slot_usec = self.novo_slot();
            let slot_sec = self.novo_slot();
            let slot_ms = self.novo_slot();
            // gettimeofday(&timeval, NULL)
            self.emissor.lea(Reg::Rdi, Reg::Rbp, desloc_slot(slot_sec));
            self.emissor.xor_reg_reg(Reg::Rsi, Reg::Rsi); // timezone = NULL
            // Pré-zera o buffer (defensivo: nunca lê resíduo de pilha).
            self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_sec), Reg::Rax);
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_usec), Reg::Rax);
            if self.formato == FormatoObjeto::Macho64 {
                self.emissor.call_alvo("__plt_gettimeofday");
            } else {
                self.emissor.mov_reg_imm32(Reg::Rax, 96); // SYS_gettimeofday
                self.emissor.syscall();
            }
            // ms = tv_sec * 1000 + tv_usec / 1000 (truncado, como a VM)
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_usec));
            self.emissor.mov_reg_imm64(Reg::Rcx, 1000);
            self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
            self.emissor.div_reg(Reg::Rcx); // rax = usec / 1000
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_ms), Reg::Rax);
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_sec));
            self.emissor.mov_reg_imm64(Reg::Rcx, 1000);
            self.emissor.imul_reg_reg(Reg::Rax, Reg::Rcx); // rax = sec * 1000
            self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, desloc_slot(slot_ms));
            self.emissor.add_reg_reg(Reg::Rax, Reg::Rdx); // total em ms
            self.slot_atual = marca;
            return Ok(Categoria::Inteiro);
        }

        // Built-in canal_novo(): aloca {buf, len, cap, esperando, entregue}.
        if nome == "canal_novo" {
            self.usou_canais = true;
            self.usou_async = true;
            self.garantir_globais_async();
            self.garantir_heap();
            self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
            self.emissor.call_alvo("_fib_canal_novo");
            return Ok(Categoria::Ponteiro);
        }
        // Built-in send(canal, valor): entrega direta ao receptor suspenso ou
        // bufferiza (o buffer cresce conforme o necessário).
        if nome == "send" {
            if args.len() != 2 {
                return Err("send espera 2 argumentos".to_string());
            }
            self.usou_canais = true;
            self.usou_async = true;
            self.garantir_globais_async();
            self.garantir_heap();
            self.garantir_heap();
            let marca = self.slot_atual;
            let slot_c = self.novo_slot();
            let cat_c = self.compilar_expressao(&args[0])?;
            if cat_c != Categoria::Ponteiro {
                return Err("send espera um canal".to_string());
            }
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_c), Reg::Rax);
            let slot_v = self.novo_slot();
            let cat_v = self.compilar_expressao(&args[1])?;
            if cat_v.eh_float() {
                return Err("canais de float ainda não suportados em código nativo".to_string());
            }
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_v), Reg::Rax);
            self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, desloc_slot(slot_c));
            self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, desloc_slot(slot_v));
            self.emissor.call_alvo("_fib_canal_enviar");
            self.slot_atual = marca;
            return Ok(Categoria::Unidade);
        }
        // Built-in recv(canal): lê do buffer ou suspende a corotina até um send.
        if nome == "recv" {
            if args.len() != 1 {
                return Err("recv espera 1 argumento".to_string());
            }
            self.usou_canais = true;
            self.usou_async = true;
            self.garantir_globais_async();
            self.garantir_heap();
            let cat_c = self.compilar_expressao(&args[0])?;
            if cat_c != Categoria::Ponteiro {
                return Err("recv espera um canal".to_string());
            }
            self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
            self.emissor.call_alvo("_fib_canal_receber");
            return Ok(Categoria::Inteiro);
        }

        // Built-in array_tamanho(arr): lê o campo `len` do cabeçalho do array.
        if nome == "array_tamanho" {
            if args.len() != 1 {
                return Err("array_tamanho espera 1 argumento".to_string());
            }
            let cat = self.compilar_expressao(&args[0])?;
            if cat != Categoria::Ponteiro {
                return Err("array_tamanho espera um array".to_string());
            }
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 8); // rax = len
            return Ok(Categoria::Inteiro);
        }

        // Built-in array_empurrar(arr, valor): retorna um NOVO array com o
        // valor acrescentado (semântica de valor da VM; o original não muda).
        if nome == "array_empurrar" {
            if args.len() != 2 {
                return Err("array_empurrar espera 2 argumentos".to_string());
            }
            self.garantir_heap();
            self.usou_array_empurrar = true;
            let marca = self.slot_atual;
            let slot_arr = self.novo_slot();
            let cat_arr = self.compilar_expressao(&args[0])?;
            if cat_arr != Categoria::Ponteiro {
                return Err("array_empurrar espera um array".to_string());
            }
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_arr), Reg::Rax);
            let slot_val = self.novo_slot();
            let cat_val = self.compilar_expressao(&args[1])?;
            if cat_val.eh_float() {
                return Err("arrays de float ainda não suportados em código nativo".to_string());
            }
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_val), Reg::Rax);
            // rdi = arr (cabeçalho), rsi = valor
            self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, desloc_slot(slot_arr));
            self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, desloc_slot(slot_val));
            self.emissor.call_alvo("_array_empurrar");
            self.slot_atual = marca;
            return Ok(Categoria::Ponteiro);
        }

        // Chamada de closure (v0.22.0): variável local que guarda uma
        // closure — chamada indireta com o objeto {código, env} no heap.
        if !self.funcoes.contains_key(nome) {
            if let Some(var) = self.resolver_variavel(nome) {
                if var.eh_closure {
                    // v0.29.0: closure async → corrotina + futuro.
                    if var.closure_async {
                        return self.compilar_chamada_closure_async(nome, &var, args);
                    }
                    return self.compilar_chamada_closure(nome, &var, args);
                }
            }
        }

        // Built-in join(h) (v0.24.0; join tipado desde a v0.25.0): espera o
        // isolate terminar e devolve o resultado com o tipo de retorno do
        // alvo do spawn quando o handle é rastreado (`let h = spawn f(...)`
        // ou `join(spawn f())` direto); handle não rastreado cai em Inteiro.
        // Erro dentro do isolate é relançado aqui como erro dinâmico
        // capturável ("isolate: <msg>"), mesma semântica da VM. O handle é o
        // ctx do isolate: status em +32 (polling), resultado em +40.
        if nome == "join" {
            if args.len() != 1 {
                return Err("join espera 1 argumento".to_string());
            }
            if self.formato == FormatoObjeto::Pe64 {
                return Err(
                    "join não é suportado no alvo Windows (PE) ainda — execute \
                     com 'fib run' (VM)"
                        .to_string(),
                );
            }
            self.usou_spawn = true;
            self.garantir_heap();
            let marca = self.slot_atual;
            let slot_h = self.novo_slot();
            let cat = self.compilar_expressao(&args[0])?;
            if !matches!(cat, Categoria::Inteiro) {
                return Err(
                    "join espera o identificador de isolate devolvido por spawn \
                     (inteiro)"
                        .to_string(),
                );
            }
            self.armazenar_slot(slot_h, cat);
            // v0.25.0: join tipado — a categoria do resultado acompanha o
            // retorno do alvo do spawn (handle rastreado); senão Inteiro.
            let mut cat_resultado = Categoria::Inteiro;
            match &args[0] {
                Expressao::Spawn { nome: alvo_fn, .. } => {
                    if let Some(a) = self.funcoes.get(alvo_fn) {
                        if let Ok(c) = self.categoria_de_tipo(&a.retorno) {
                            cat_resultado = c;
                        }
                    }
                }
                Expressao::Identificador(v) => {
                    if let Some(vl) = self.resolver_variavel(v) {
                        if let Some(c) = vl.isolate_ret {
                            cat_resultado = c;
                        }
                    }
                }
                _ => {}
            }
            let slot_st = self.novo_slot(); // status de saída (wait4)
            let slot_sec = self.novo_slot(); // timespec do polling
            let slot_nsec = self.novo_slot();
            if self.formato == FormatoObjeto::Macho64 {
                self.garantir_externo("pthread_join");
                self.garantir_externo("nanosleep");
            }
            let rot_j_topo = self.emissor.rotulo_unico("join_topo");
            let rot_j_err = self.emissor.rotulo_unico("join_err");
            let rot_j_sono = self.emissor.rotulo_unico("join_sono");
            let rot_j_fim = self.emissor.rotulo_unico("join_fim");

            self.emissor.rotulo(&rot_j_topo);
            // status = [ctx+32]: 0 = rodando, 1 = concluído, 2 = erro.
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_h));
            self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rax, 32);
            self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
            self.emissor.jcc_alvo(Cond::E, &rot_j_sono);
            self.emissor.cmp_reg_imm32(Reg::Rcx, 2);
            self.emissor.jcc_alvo(Cond::E, &rot_j_err);
            // Concluído: limpa e devolve o resultado ([ctx+40]) — flutuante
            // volta em xmm0 (bits gravados pelo corpo do isolate).
            self.emitir_join_limpar(slot_h, slot_st);
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_h));
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 40);
            if matches!(cat_resultado, Categoria::Flutuante) {
                self.emissor.movq_xmm_reg(0, Reg::Rax);
            }
            self.emissor.jmp_alvo(&rot_j_fim);

            // Erro: limpa e levanta "isolate: <msg>" aqui (capturável por
            // try do mesmo quadro ou de quadros chamadores — como na VM).
            self.emissor.rotulo(&rot_j_err);
            self.emitir_join_limpar(slot_h, slot_st);
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_h));
            self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rax, 48); // msg
            self.precisa_abort = true;
            if let Some(ctx_try) = self.pilha_tries.last() {
                let handler = ctx_try.handler_label.clone();
                let msg_slot = ctx_try.msg_slot;
                self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(msg_slot), Reg::Rdi);
                self.emissor.jmp_alvo(&handler);
            } else {
                self.emissor.call_alvo("_fib_error");
            }

            // Rodando: dorme 100µs e reconsulta (sem lock durante o sono).
            self.emissor.rotulo(&rot_j_sono);
            self.emissor.mov_reg_imm32(Reg::Rax, 0);
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_sec), Reg::Rax);
            self.emissor.mov_reg_imm32(Reg::Rax, 100000);
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_nsec), Reg::Rax);
            self.emissor.lea(Reg::Rdi, Reg::Rbp, desloc_slot(slot_sec));
            self.emissor.xor_reg_reg(Reg::Rsi, Reg::Rsi);
            if self.formato == FormatoObjeto::Macho64 {
                self.emissor.call_alvo("__plt_nanosleep");
            } else {
                self.emissor.mov_reg_imm32(Reg::Rax, 35); // SYS_nanosleep
                self.emissor.syscall();
            }
            self.emissor.jmp_alvo(&rot_j_topo);

            self.emissor.rotulo(&rot_j_fim);
            self.slot_atual = marca;
            return Ok(cat_resultado);
        }

        // Built-ins da tabela genérica que este backend ainda não implementa
        // (ex: fs::*, ler_linha, string_para_inteiro): erro claro apontando
        // para a VM (referência de comportamento), em vez de "não declarada".
        if builtins::buscar(nome).is_some() {
            return Err(format!(
                "built-in '{}' ainda não é suportado no backend nativo \
                 (disponível apenas na VM) — execute com 'fib run'",
                nome
            ));
        }

        let assinatura = self
            .funcoes
            .get(nome)
            .cloned()
            .ok_or_else(|| format!("função '{}' não declarada", nome))?;
        let n_fixos = assinatura.params.len();
        if assinatura.variadica {
            if args.len() < n_fixos {
                return Err(format!(
                    "função variádica '{}' espera ao menos {} argumento(s), recebeu {}",
                    nome, n_fixos, args.len()
                ));
            }
        } else if args.len() != n_fixos {
            return Err(format!(
                "função '{}' espera {} argumento(s), recebeu {}",
                nome, n_fixos, args.len()
            ));
        }

        // Avalia cada argumento e guarda em um slot temporário.
        let marca = self.slot_atual;
        let mut slots: Vec<usize> = Vec::with_capacity(args.len());
        let mut cats: Vec<Categoria> = Vec::with_capacity(args.len());
        for arg in args {
            let slot = self.novo_slot();
            let categoria = self.compilar_expressao(arg)?;
            self.armazenar_slot(slot, categoria);
            slots.push(slot);
            cats.push(categoria);
            // Locais de blocos internos já saíram de escopo; libera os slots.
            self.slot_atual = slot + 1;
        }

        // Carrega os argumentos nos registradores da ABI System V.
        let mut ig = 0usize;
        let mut ix = 0usize;
        for i in 0..args.len() {
            let esperado = match assinatura.params.get(i) {
                Some(t) => Some((t.clone(), self.categoria_de_tipo(t)?)),
                None => None,
            };
            let eh_float = match &esperado {
                Some((_, cat_esp)) => {
                    if cat_esp.eh_float() != cats[i].eh_float() {
                        return Err(format!(
                            "argumento {} de '{}': esperado {:?}, mas o valor gerado é {:?}",
                            i + 1,
                            nome,
                            cat_esp,
                            cats[i]
                        ));
                    }
                    cat_esp.eh_float()
                }
                None => cats[i].eh_float(),
            };
            let disp = desloc_slot(slots[i]);
            if eh_float {
                if ix >= 8 {
                    return Err(format!(
                        "chamada a '{}': mais de 8 argumentos flutuantes não são suportados",
                        nome
                    ));
                }
                self.emissor.movsd_xmm_mem(ix as u8, Reg::Rbp, disp);
                if let Some((Tipo::Primitivo(TipoPrimitivo::F32), _)) = &esperado {
                    self.emissor.cvtsd2ss(ix as u8, ix as u8);
                }
                ix += 1;
            } else {
                if ig >= 6 {
                    return Err(format!(
                        "chamada a '{}': mais de 6 argumentos inteiros/ponteiro não são suportados",
                        nome
                    ));
                }
                self.emissor.mov_reg_mem(REGS_ARG_GPR[ig], Reg::Rbp, disp);
                ig += 1;
            }
        }

        if assinatura.variadica {
            // ABI System V: AL = número de registradores vetoriais usados em
            // chamadas variádicas.
            self.emissor.mov_reg_imm32(Reg::Rax, ix as u32);
        }
        // Chamada `async`: cria corotina + futuro e devolve o id do futuro.
        if assinatura.assincrona {
            self.usou_async = true;
            self.garantir_globais_async();
            self.garantir_heap();
            self.emitir_endereco_rotulo(Reg::Rax, nome);
            self.emitir_sched(Reg::Rcx, Self::G_FN_PEND);
            self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rax);
            // v0.29.0: env só para closures async — funções nomeadas têm 0.
            self.emitir_sched(Reg::Rcx, Self::G_FN_ENV);
            self.emissor.mov_mem_imm32(Reg::Rcx, 0, 0);
            self.emissor.call_alvo("_fib_nova_corotina");
            self.slot_atual = marca;
            return Ok(Categoria::Inteiro);
        }
        let alvo = if assinatura.externa {
            format!("__plt_{}", nome)
        } else {
            nome.to_string()
        };
        self.emissor.call_alvo(&alvo);
        self.slot_atual = marca;

        let categoria_ret = self.ajustar_retorno(&assinatura.retorno)?;
        Ok(categoria_ret)
    }

    // --------- Paralelismo real: spawn/join (v0.24.0) ---------

    /// `spawn nome(args)`: executa a função num ISOLATE — thread do sistema
    /// com pilha própria (1 MiB via `clone` no ELF; `pthread_create` no
    /// Mach-O). O identificador devolvido à linguagem é o contexto do
    /// isolate (um `Inteiro`); `join(h)` o consulta (status em polling) e
    /// recolhe a thread. Erros dentro do isolate viram erro dinâmico
    /// capturável no join ("isolate: <msg>"), como na VM.
    ///
    /// Limitações v0.24.0/v0.25.0 (erro de compilação claro, nunca
    /// divergência silenciosa): alvo não pode ser async/externa/variádica;
    /// parâmetros e argumentos são escalares, texto, ponteiros (canais) ou
    /// closures (máx. 6 inteiros/ponteiro e 8 flutuantes) — closures são
    /// portáveis desde a v0.28.0 (heap compartilhado). O
    /// retorno pode ser escalar (inteiro/bool/char/f64), string ou Unit — o
    /// join tipado (v0.25.0) devolve o resultado com o tipo de retorno do
    /// alvo quando o handle é rastreado (`let h = spawn f(...)` ou
    /// `join(spawn f())`); handle não rastreado cai em Inteiro. Struct/array
    /// como retorno continuam rejeitados. PE não suportado.
    fn compilar_spawn_nativo(
        &mut self,
        nome: &str,
        args: &[Expressao],
    ) -> Result<Categoria, String> {
        // Nome limpo para a mensagem (o resolver aplica o prefixo de módulo
        // "@m<hash>." nas funções).
        let nome_limpo = if nome.starts_with("@m") {
            nome.rsplit_once('.')
                .map(|(_, n)| n.to_string())
                .unwrap_or_else(|| nome.to_string())
        } else {
            nome.to_string()
        };
        if self.formato == FormatoObjeto::Pe64 {
            return Err(format!(
                "spawn {} não é suportado no alvo Windows (PE) ainda — execute \
                 com 'fib run' (VM)",
                nome_limpo
            ));
        }
        let assinatura = self
            .funcoes
            .get(nome)
            .cloned()
            .ok_or_else(|| format!("função '{}' não declarada (spawn)", nome_limpo))?;
        if assinatura.assincrona {
            return Err(format!(
                "spawn {}: função async não pode ser isolate no backend nativo",
                nome_limpo
            ));
        }
        if assinatura.variadica {
            return Err(format!(
                "spawn {}: função variádica não pode ser isolate",
                nome_limpo
            ));
        }
        if assinatura.externa {
            return Err(format!(
                "spawn {}: função externa não pode ser isolate",
                nome_limpo
            ));
        }
        if args.len() != assinatura.params.len() {
            return Err(format!(
                "spawn '{}': espera {} argumento(s), recebeu {}",
                nome_limpo,
                assinatura.params.len(),
                args.len()
            ));
        }
        // Retorno: escalares (inteiros, bool, char, flutuante), string ou
        // Unit. v0.25.0: o join é tipado — `join(h)` devolve o resultado com
        // a categoria de retorno do alvo quando o handle é rastreado
        // (`let h = spawn f(...)` ou `join(spawn f())`); Unit devolve 0 (o
        // formato `fn falha()` sem retorno dos testes de erro da VM depende
        // disso). Struct/array como retorno continuam rejeitados (join não
        // teria como impressões com o tipo concreto).
        let cat_ret = self.categoria_de_tipo(&assinatura.retorno)?;
        if !matches!(
            cat_ret,
            Categoria::Inteiro
                | Categoria::Booleano
                | Categoria::Caractere
                | Categoria::Unidade
                | Categoria::Flutuante
                | Categoria::Texto
        ) {
            return Err(format!(
                "spawn '{}': retorno {:?} não é suportado em isolate no backend \
                 nativo (use i64, bool, char, f64, string ou Unit)",
                nome_limpo, cat_ret
            ));
        }
        let zerar_resultado = matches!(cat_ret, Categoria::Unidade);
        let ret_float = matches!(cat_ret, Categoria::Flutuante);
        // Parâmetros: escalares + ponteiros (canal/string — qword na lane
        // de inteiros; o espaço de endereçamento é compartilhado, então o
        // dado apontado NÃO é isolado: message passing por canal é o padrão
        // seguro). Closures não são portáveis (erro claro, como na VM).
        // Limites da ABI: máx. 6 inteiros/ponteiros e 8 flutuantes.
        let mut n_int = 0usize;
        let mut n_float = 0usize;
        for (i, p) in assinatura.params.iter().enumerate() {
            // v0.28.0: closures SÃO portáveis (objeto {código, env} no heap
            // compartilhado — qword na lane de inteiros).
            let cat = self.categoria_de_tipo(p)?;
            match cat {
                Categoria::Inteiro
                | Categoria::Booleano
                | Categoria::Caractere
                | Categoria::Texto
                | Categoria::Ponteiro => {
                    n_int += 1;
                    if n_int > 6 {
                        return Err(format!(
                            "spawn '{}': mais de 6 argumentos inteiros/ponteiro \
                             não são suportados em isolate",
                            nome_limpo
                        ));
                    }
                }
                Categoria::Flutuante => {
                    n_float += 1;
                    if n_float > 8 {
                        return Err(format!(
                            "spawn '{}': mais de 8 argumentos flutuantes não são \
                             suportados em isolate",
                            nome_limpo
                        ));
                    }
                }
                Categoria::Unidade => {
                    return Err(format!(
                        "spawn '{}': parâmetro {} não é suportado em isolate",
                        nome_limpo,
                        i + 1
                    ))
                }
            }
        }

        self.usou_spawn = true;
        self.garantir_heap();

        // Avalia os argumentos em slots temporários (padrão das chamadas).
        let marca = self.slot_atual;
        let mut slots: Vec<usize> = Vec::with_capacity(args.len());
        let mut cats: Vec<Categoria> = Vec::with_capacity(args.len());
        for arg in args {
            let slot = self.novo_slot();
            let categoria = self.compilar_expressao(arg)?;
            self.armazenar_slot(slot, categoria);
            slots.push(slot);
            cats.push(categoria);
            self.slot_atual = slot + 1;
        }

        // Valida os argumentos e monta o plano de empacotamento: inteiros em
        // ctx+64+k*8 (na ordem), flutuantes em ctx+64+n_int*8+j*8. Cada
        // parâmetro carrega do ctx para o registrador de ABI correspondente.
        let mut plano: Vec<(i64, bool, usize)> = Vec::new();
        let mut ig = 0usize;
        let mut ix = 0usize;
        for i in 0..args.len() {
            let cat = cats[i];
            if !matches!(
                cat,
                Categoria::Inteiro
                    | Categoria::Booleano
                    | Categoria::Caractere
                    | Categoria::Flutuante
                    | Categoria::Texto
                    | Categoria::Ponteiro
            ) {
                return Err(format!(
                    "spawn '{}': argumento {} não é suportado em isolate \
                     (apenas escalares, texto e ponteiros/canais)",
                    nome_limpo,
                    i + 1
                ));
            }
            let cat_param = self.categoria_de_tipo(&assinatura.params[i])?;
            if cat_param.eh_float() != cat.eh_float() {
                return Err(format!(
                    "spawn '{}': argumento {} — esperado {:?}, mas o valor \
                     gerado é {:?}",
                    nome_limpo,
                    i + 1,
                    cat_param,
                    cat
                ));
            }
            if cat.eh_float() {
                plano.push((64 + (n_int * 8 + ix * 8) as i64, true, ix));
                ix += 1;
            } else {
                plano.push((64 + (ig * 8) as i64, false, ig));
                ig += 1;
            }
        }

        // ctx = _fib_alloc(256): {+0 fn, +8 corpo, +16 n_int, +24 n_float,
        // +32 status, +40 resultado, +48 erro_msg, +56 tid/pid, +64 args}.
        self.emissor.mov_reg_imm32(Reg::Rdi, 256);
        self.emissor.call_alvo("_fib_alloc");
        let slot_ctx = self.novo_slot();
        self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_ctx), Reg::Rax);
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, desloc_slot(slot_ctx)); // rdx = ctx
        self.emitir_endereco_rotulo(Reg::Rax, nome);
        self.emissor.mov_mem_reg(Reg::Rdx, 0, Reg::Rax); // ctx.fn = alvo
        let rot_corpo = format!("_fib_corpo_iso_{}", self.contador_spawns);
        self.contador_spawns += 1;
        self.emitir_endereco_rotulo(Reg::Rax, &rot_corpo);
        self.emissor.mov_mem_reg(Reg::Rdx, 8, Reg::Rax); // ctx.corpo = corpo
        self.emissor.mov_reg_imm32(Reg::Rax, n_int as u32);
        self.emissor.mov_mem_reg(Reg::Rdx, 16, Reg::Rax);
        self.emissor.mov_reg_imm32(Reg::Rax, n_float as u32);
        self.emissor.mov_mem_reg(Reg::Rdx, 24, Reg::Rax);
        self.emissor.mov_mem_imm32(Reg::Rdx, 32, 0); // status = rodando
        self.emissor.mov_mem_imm32(Reg::Rdx, 40, 0); // resultado
        self.emissor.mov_mem_imm32(Reg::Rdx, 48, 0); // erro_msg
        // v0.26.0: estado de escalonamento por isolate (corrotinas dentro de
        // isolate): bloco zerado no heap (calloc — o _fib_alloc não zera);
        // sem async no programa o campo fica 0 (r15 do isolate ≠ base do
        // main ⟺ isolate continua correto em is_current_isolate). O stub de
        // entrada carrega [ctx+192] em r15.
        self.emissor.mov_mem_imm32(Reg::Rdx, 192, 0);
        if self.usou_async {
            self.emissor.mov_reg_imm32(Reg::Rdi, 1);
            self.emissor.mov_reg_imm32(Reg::Rsi, Self::BSS_ASYNC_TAM as u32);
            self.emissor.call_alvo("_fib_calloc"); // rax = bloco (zerado)
            self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, desloc_slot(slot_ctx));
            self.emissor.mov_mem_reg(Reg::Rdx, 192, Reg::Rax);
        }

        // Empacota os argumentos no ctx.
        for i in 0..plano.len() {
            let (off, eh_float, _) = plano[i];
            if eh_float {
                self.emissor.movsd_xmm_mem(0, Reg::Rbp, desloc_slot(slots[i]));
                self.emissor.movq_mem_xmm(Reg::Rdx, off as i32, 0);
            } else {
                self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slots[i]));
                self.emissor.mov_mem_reg(Reg::Rdx, off as i32, Reg::Rax);
            }
        }
        // Corpo do isolate: emitido após o código de topo (a execução linear
        // nunca cai nele — entrada só via chamada indireta a partir do stub).
        self.spawns_pendentes
            .push((rot_corpo, plano, zerar_resultado, ret_float));

        // Limite suave de isolates vivos (mensagem clara em vez de exaustão).
        self.emitir_heap_global(Reg::R11, Self::HEAP_VIVOS);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::R11, 0);
        self.emissor.cmp_reg_imm32(Reg::Rax, Self::MAX_ISOLATES as i32);
        let rot_thread_err = self.emissor.rotulo_unico("spawn_thread_err");
        let rot_fim_spawn = self.emissor.rotulo_unico("spawn_fim");
        let rot_cheio = self.emissor.rotulo_unico("spawn_cheio");
        self.emissor.jcc_alvo(Cond::Ge, &rot_cheio);

        if self.formato == FormatoObjeto::Elf64 {
            // Pilha de 1 MiB para o isolate (mmap anônimo).
            self.emissor.xor_reg_reg(Reg::Rdi, Reg::Rdi);
            self.emissor.mov_reg_imm32(Reg::Rsi, 0x100000);
            self.emissor.mov_reg_imm32(Reg::Rdx, 3); // PROT_READ|PROT_WRITE
            self.emissor.mov_reg_imm32(Reg::R10, 0x22); // PRIVATE|ANONYMOUS
            self.emissor.mov_reg_imm64(Reg::R8, u64::MAX); // fd = -1
            self.emissor.xor_reg_reg(Reg::R9, Reg::R9);
            self.emissor.mov_reg_imm32(Reg::Rax, 9); // SYS_mmap
            self.emissor.syscall();
            // rax >= -4096 (sem sinal) → falha.
            self.emissor.mov_reg_imm64(Reg::Rcx, u64::MAX - 4095);
            self.emissor.cmp_reg_reg(Reg::Rax, Reg::Rcx);
            self.emissor.jcc_alvo(Cond::Ae, &rot_thread_err);
            // [top-16] = ctx: rsp inicial do filho aponta para o ctx (o stub
            // de entrada o encontra em [rsp], depois em [rbp+8]).
            self.emissor.add_reg_imm32(Reg::Rax, 0x100000 - 16);
            self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, desloc_slot(slot_ctx));
            self.emissor.mov_mem_reg(Reg::Rax, 0, Reg::Rdx);
            // clone(flags, stack, ptid, tls, ctid) — 0x40F00 =
            // VM|FS|FILES|SIGHAND|SYSVSEM (sem CLONE_THREAD: o filho é um
            // grupo próprio, recolhível com wait4 no join).
            self.emissor.mov_reg_imm32(Reg::Rdi, 0x40F00);
            self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rax); // pilha = top-16
            self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx); // ptid = NULL
            self.emissor.xor_reg_reg(Reg::R10, Reg::R10); // tls = 0
            self.emissor.mov_reg_mem(Reg::R8, Reg::Rbp, desloc_slot(slot_ctx));
            self.emissor.add_reg_imm32(Reg::R8, 56); // ctid = ctx+56
            self.emissor.mov_reg_imm32(Reg::Rax, 56); // SYS_clone
            self.emissor.syscall();
            // Filho (rax = 0): entra no stub de entrada na pilha nova (o
            // registro de "estou num isolate" é feito pela cadeia de rbp —
            // o stub empurra MAGIC antes de qualquer chamada).
            self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
            self.emissor.jcc_alvo(Cond::E, "_fib_isolate_entry");
            // Pai: rax < 0 → falha.
            self.emissor.jcc_alvo(Cond::S, &rot_thread_err);
        } else {
            // Mach-O: pthread_create(&tid, NULL, _fib_isolate_start, ctx).
            self.garantir_externo("pthread_create");
            self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, desloc_slot(slot_ctx));
            self.emissor.add_reg_imm32(Reg::Rdi, 56); // &tid = ctx+56
            self.emissor.xor_reg_reg(Reg::Rsi, Reg::Rsi); // attr = NULL
            self.emitir_endereco_rotulo(Reg::Rdx, "_fib_isolate_start");
            self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, desloc_slot(slot_ctx)); // arg = ctx
            self.emissor.call_alvo("__plt_pthread_create");
            self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
            self.emissor.jcc_alvo(Cond::Ne, &rot_thread_err);
        }
        // isolados_vivos++ (atômico — gate do recv em polling).
        self.emitir_heap_global(Reg::R11, Self::HEAP_VIVOS);
        self.emissor.lock_incq_mem64(Reg::R11, 0);
        self.emissor.jmp_alvo(&rot_fim_spawn);

        self.emissor.rotulo(&rot_thread_err);
        self.emitir_string_ptr(Reg::Rdi, "fib: falha ao criar isolate\n");
        self.precisa_abort = true;
        self.emissor.call_alvo("_fib_abort");
        self.emissor.rotulo(&rot_cheio);
        self.emitir_string_ptr(Reg::Rdi, "fib: limite de 64 isolates vivos atingido\n");
        self.precisa_abort = true;
        self.emissor.call_alvo("_fib_abort");

        self.emissor.rotulo(&rot_fim_spawn);
        // O identificador do isolate é o próprio ctx (Inteiro).
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_ctx));
        self.slot_atual = marca;
        Ok(Categoria::Inteiro)
    }

    /// Corpo do isolate (um por site de `spawn`): carrega os argumentos do
    /// ctx para os registradores de ABI (offsets estáticos do plano), chama
    /// a função alvo e grava resultado + status (ordem store-store do x86:
    /// resultado antes de status — o join lê status e só então resultado).
    fn emitir_corpo_iso(
        &mut self,
        pend: &(String, Vec<(i64, bool, usize)>, bool, bool),
    ) {
        let (rotulo, plano, zerar, ret_float) = pend;
        self.rotulo_auxiliar(rotulo);
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x30]); // sub rsp, 48
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rdi); // ctx
        for (off, eh_float, idx) in plano {
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -8); // ctx
            if *eh_float {
                self.emissor.movsd_xmm_mem(*idx as u8, Reg::Rax, *off as i32);
            } else {
                self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rax, *off as i32);
                self.emissor.mov_reg_reg(REGS_ARG_GPR[*idx], Reg::Rdx);
            }
        }
        // Chama o alvo: rax = [ctx+0].
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -8);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emissor.call_reg(Reg::Rax);
        if self.usou_async {
            // v0.26.0: drena as corrotinas fire-and-forget do isolate antes
            // de concluir (espelha o loop da VM, que roda até as corrotinas
            // terminarem) — o escalonador é o bloco do isolate (r15).
            self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rax);
            self.emissor.call_alvo("_fib_aguardar_todas");
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -16);
        }
        // resultado = rax (bits de xmm0 quando o alvo retorna flutuante; 0
        // quando retorna Unit); status = 1 (concluído). Ordens store-store do
        // x86: resultado antes de status — o join lê status e só então
        // resultado.
        if *ret_float {
            self.emissor.movq_reg_xmm(Reg::Rax, 0);
        }
        if *zerar {
            self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
        }
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -8);
        self.emissor.mov_mem_reg(Reg::Rcx, 40, Reg::Rax);
        self.emissor.mov_mem_imm32(Reg::Rcx, 32, 1);
        self.emissor.leave();
        self.emissor.ret();
    }

    /// Stubs de entrada do isolate (v0.24.0). ELF: `_fib_isolate_entry` — o
    /// filho do `clone` começa aqui (rsp = top-16, [rsp] = ctx). Mach-O:
    /// `_fib_isolate_start` — rotina de início do `pthread_create` (rdi =
    /// ctx); retorna à libSystem ao concluir (thread recolhível via
    /// `pthread_join`). Ambos montam o frame mágico ([rbp] = MAGIC,
    /// [rbp-8] = ctx) que `_fib_error` usa para direcionar erros ao ctx.
    fn emitir_stubs_isolates(&mut self) {
        if self.formato == FormatoObjeto::Macho64 {
            self.rotulo_auxiliar("_fib_isolate_start");
            self.emissor.push(Reg::Rbp); // callee-saved para a libSystem
            self.emissor.mov_reg_imm64(Reg::Rax, MAGIC_ISO);
            self.emissor.push(Reg::Rax); // [rbp] = MAGIC
            self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
            self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32
            self.emissor.mov_reg_mem(Reg::R15, Reg::Rdi, 192); // r15 = escalonamento do isolate
            // v0.30.0: r12 = 0 — sentinela "não sou corrotina".
            self.emissor.xor_reg_reg(Reg::R12, Reg::R12);
            self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rdi); // [rbp-8] = ctx
            self.emissor.call_mem(Reg::Rdi, 8); // corpo(ctx)
            // Concluído: restaura o quadro e retorna (pthread_exit implícito
            // da libSystem — a thread fica recolhível).
            self.emissor.mov_reg_reg(Reg::Rsp, Reg::Rbp);
            self.emissor.pop(Reg::Rax); // descarta MAGIC
            self.emissor.pop(Reg::Rbp);
            self.emissor.ret();
        } else {
            self.rotulo_auxiliar("_fib_isolate_entry");
            // rsp = top-16; [rsp] = ctx (gravado pelo site do spawn).
            self.emissor.mov_reg_imm64(Reg::Rax, MAGIC_ISO);
            self.emissor.push(Reg::Rax); // [rbp] = MAGIC
            self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp); // [rbp+8] = ctx
            self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x28]); // sub rsp, 40
            self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, 8); // ctx
            self.emissor.mov_reg_mem(Reg::R15, Reg::Rdx, 192); // r15 = escalonamento do isolate
            // v0.30.0: r12 = 0 — sentinela "não sou corrotina" (o alvo do
            // isolate faz await como a main).
            self.emissor.xor_reg_reg(Reg::R12, Reg::R12);
            self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rdx); // [rbp-8] = ctx
            self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rdx);
            self.emissor.call_mem(Reg::Rdx, 8); // corpo(ctx)
            // Concluído: encerra o filho (o join recolhe com wait4).
            self.emissor.mov_reg_imm32(Reg::Rax, 60); // SYS_exit
            self.emissor.mov_reg_imm32(Reg::Rdi, 60);
            self.emissor.syscall();
            self.emissor.bytes(&[0x0F, 0x0B]); // ud2 (exit não retorna)
        }
    }

    /// Limpeza após a conclusão do isolate (no join): decrementa a contagem
    /// de isolates vivos (atômico) e recolhe a thread (`wait4` no ELF;
    /// `pthread_join` no Mach-O). Clobbera registradores caller-saved; não
    /// toca rbp. `slot_h` guarda o ctx (handle), `slot_st` o status de
    /// saída do wait4.
    fn emitir_join_limpar(&mut self, slot_h: usize, slot_st: usize) {
        self.emitir_heap_global(Reg::R11, Self::HEAP_VIVOS);
        self.emissor.lock_decq_mem64(Reg::R11, 0);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_h)); // ctx
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rax, 56); // tid/pid
        if self.formato == FormatoObjeto::Macho64 {
            self.emissor.xor_reg_reg(Reg::Rsi, Reg::Rsi);
            self.emissor.call_alvo("__plt_pthread_join");
        } else {
            self.emissor.lea(Reg::Rsi, Reg::Rbp, desloc_slot(slot_st)); // &status
            self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx); // options
            self.emissor.xor_reg_reg(Reg::R10, Reg::R10); // rusage
            self.emissor.mov_reg_imm32(Reg::Rax, 61); // SYS_wait4
            self.emissor.syscall();
        }
    }

    /// Ajusta o valor de retorno em `rax`/`xmm0` após uma chamada, conforme
    /// a largura e a sinalização do tipo declarado (ABI C).
    fn ajustar_retorno(&mut self, tipo: &Tipo) -> Result<Categoria, String> {
        match tipo {
            Tipo::Primitivo(TipoPrimitivo::I8) => self.emissor.movsx8(Reg::Rax, Reg::Rax),
            Tipo::Primitivo(TipoPrimitivo::I16) => self.emissor.movsx16(Reg::Rax, Reg::Rax),
            Tipo::Primitivo(TipoPrimitivo::I32) => self.emissor.movsxd(Reg::Rax, Reg::Rax),
            Tipo::Primitivo(TipoPrimitivo::U8) | Tipo::Primitivo(TipoPrimitivo::Bool) => {
                self.emissor.movzx8(Reg::Rax, Reg::Rax)
            }
            Tipo::Primitivo(TipoPrimitivo::U16) => self.emissor.movzx16(Reg::Rax, Reg::Rax),
            Tipo::Primitivo(TipoPrimitivo::U32) | Tipo::Primitivo(TipoPrimitivo::Char) => {
                self.emissor.mov32(Reg::Rax, Reg::Rax)
            }
            Tipo::Primitivo(TipoPrimitivo::F32) => self.emissor.cvtss2sd(0, 0),
            Tipo::Primitivo(TipoPrimitivo::I64)
            | Tipo::Primitivo(TipoPrimitivo::U64)
            | Tipo::Primitivo(TipoPrimitivo::F64)
            | Tipo::Primitivo(TipoPrimitivo::String)
            | Tipo::Primitivo(TipoPrimitivo::Nulo)
            | Tipo::Ponteiro(_) => {}
            Tipo::Primitivo(TipoPrimitivo::Unidade) => {
                self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
            }
            Tipo::Nomeado(n) if self.structs.contains_key(n) => {}
            Tipo::Vetor(_) => {}
            // Closure (v0.22.0): ponteiro do objeto {código, env} — sem
            // conversão (já vem em rax).
            Tipo::Funcao(_, _) => {}
            outro => {
                return Err(format!("retorno de tipo {:?} não suportado nativamente", outro));
            }
        }
        self.categoria_de_tipo(tipo)
    }

    /// Categoria de um tipo considerando o registro de structs/arrays: um
    /// `Nomeado` que é struct conhecido e um `Vetor` (array) são ponteiros para
    /// bloco no heap (Categoria::Ponteiro). Demais casos caem em
    /// `categoria_do_tipo`.
    fn categoria_de_tipo(&self, t: &Tipo) -> Result<Categoria, String> {
        match t {
            Tipo::Nomeado(n) if self.structs.contains_key(n) => Ok(Categoria::Ponteiro),
            Tipo::Vetor(_) => Ok(Categoria::Ponteiro),
            Tipo::Canal(_) => Ok(Categoria::Ponteiro),
            // Closure (v0.22.0): ponteiro para o objeto {código, env} no heap.
            Tipo::Funcao(_, _) => Ok(Categoria::Ponteiro),
            _ => categoria_do_tipo(t),
        }
    }

    // --------- Operadores ---------

    fn emitir_setcc_rax(&mut self, cond: Cond) {
        self.emissor.setcc_reg8(Reg::Rax, cond);
        self.emissor.movzx_eax_al();
    }

    fn compilar_unario(&mut self, operador: OperadorUnario, operando: &Expressao) -> Result<Categoria, String> {
        let categoria = self.compilar_expressao(operando)?;
        match operador {
            OperadorUnario::Mais => Ok(categoria),
            OperadorUnario::Menos => {
                if categoria.eh_float() {
                    self.emissor.movq_reg_xmm(Reg::Rax, 0);
                    self.emissor.mov_reg_imm64(Reg::Rcx, 0x8000_0000_0000_0000);
                    self.emissor.xor_reg_reg(Reg::Rax, Reg::Rcx);
                    self.emissor.movq_xmm_reg(0, Reg::Rax);
                    Ok(Categoria::Flutuante)
                } else {
                    self.emissor.neg_reg(Reg::Rax);
                    Ok(categoria)
                }
            }
            OperadorUnario::Nao => {
                if categoria.eh_float() {
                    return Err("operador '!' não suportado para float".to_string());
                }
                self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
                self.emitir_setcc_rax(Cond::E);
                Ok(Categoria::Booleano)
            }
            outro => Err(format!("operador unário {:?} não suportado em código nativo", outro)),
        }
    }

    fn compilar_binario(
        &mut self,
        esquerda: &Expressao,
        operador: OperadorBinario,
        direita: &Expressao,
    ) -> Result<Categoria, String> {
        // Curto-circuito para && e ||.
        if matches!(operador, OperadorBinario::E | OperadorBinario::Ou) {
            let rot_curto = self.emissor.rotulo_unico("logico_curto");
            let rot_fim = self.emissor.rotulo_unico("logico_fim");
            let cat_e = self.compilar_expressao(esquerda)?;
            if cat_e.eh_float() {
                return Err("operador lógico exige operandos inteiros/booleanos".to_string());
            }
            self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
            if operador == OperadorBinario::E {
                self.emissor.jcc_alvo(Cond::E, &rot_curto);
            } else {
                self.emissor.jcc_alvo(Cond::Ne, &rot_curto);
            }
            let cat_d = self.compilar_expressao(direita)?;
            if cat_d.eh_float() {
                return Err("operador lógico exige operandos inteiros/booleanos".to_string());
            }
            self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
            self.emitir_setcc_rax(Cond::Ne);
            self.emissor.jmp_alvo(&rot_fim);
            self.emissor.rotulo(&rot_curto);
            if operador == OperadorBinario::E {
                self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
            } else {
                self.emissor.mov_reg_imm32(Reg::Rax, 1);
            }
            self.emissor.rotulo(&rot_fim);
            return Ok(Categoria::Booleano);
        }

        let marca = self.slot_atual;
        let slot = self.novo_slot();
        let cat_e = self.compilar_expressao(esquerda)?;
        self.armazenar_slot(slot, cat_e);
        self.slot_atual = slot + 1;
        let cat_d = self.compilar_expressao(direita)?;
        let resultado;

        // Concatenação de strings (`+` com texto). A VM converte ambos os lados
        // para texto (`valor_para_texto_concat`); o nativo faz o mesmo: lados
        // não-texto são convertidos (inteiro, bool, char, nulo) antes do
        // `_str_concat`. Float/Unit dão erro claro em vez de divergir da VM.
        if matches!(operador, OperadorBinario::Mais)
            && (cat_e == Categoria::Texto || cat_d == Categoria::Texto)
        {
            self.garantir_heap();
            let slot_dir = self.novo_slot();
            // A direita está em rax (ou xmm0, se float); preserva em um slot.
            if cat_d.eh_float() {
                self.emissor.movsd_mem_xmm(Reg::Rbp, desloc_slot(slot_dir), 0);
            } else {
                self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_dir), Reg::Rax);
            }

            if cat_e == Categoria::Texto && cat_d == Categoria::Texto {
                self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, desloc_slot(slot));
                self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, desloc_slot(slot_dir));
            } else if cat_e == Categoria::Texto {
                // Converte a direita (não-texto) para string.
                self.carregar_slot(slot_dir, cat_d);
                self.converter_para_texto(cat_d)?;
                self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, desloc_slot(slot));
                self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rax);
            } else {
                // Converte a esquerda (não-texto) para string; direita é texto.
                self.carregar_slot(slot, cat_e);
                self.converter_para_texto(cat_e)?;
                self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
                self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, desloc_slot(slot_dir));
            }
            self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
            self.emissor.call_alvo("_str_concat");
            self.slot_atual = marca;
            return Ok(Categoria::Texto);
        }

        if cat_e.eh_float() || cat_d.eh_float() {
            if !(cat_e.eh_float() && cat_d.eh_float()) {
                return Err(format!(
                    "operador {:?} mistura operandos float e não-float (não suportado)",
                    operador
                ));
            }
            // xmm0 = direita; carrega esquerda em xmm1.
            self.emissor.movsd_xmm_mem(1, Reg::Rbp, desloc_slot(slot));
            match operador {
                OperadorBinario::Mais => {
                    self.emissor.addsd(1, 0);
                    self.emissor.movsd_xmm_xmm(0, 1);
                    resultado = Categoria::Flutuante;
                }
                OperadorBinario::Menos => {
                    self.emissor.subsd(1, 0);
                    self.emissor.movsd_xmm_xmm(0, 1);
                    resultado = Categoria::Flutuante;
                }
                OperadorBinario::Vezes => {
                    self.emissor.mulsd(1, 0);
                    self.emissor.movsd_xmm_xmm(0, 1);
                    resultado = Categoria::Flutuante;
                }
                OperadorBinario::Divisao => {
                    self.emissor.divsd(1, 0);
                    self.emissor.movsd_xmm_xmm(0, 1);
                    resultado = Categoria::Flutuante;
                }
                OperadorBinario::Igual => {
                    self.emissor.ucomisd(1, 0);
                    self.emissor.setcc_reg8(Reg::Rax, Cond::Np);
                    self.emissor.setcc_reg8(Reg::Rcx, Cond::E);
                    self.emissor.and_reg8_reg8(Reg::Rax, Reg::Rcx);
                    self.emissor.movzx_eax_al();
                    resultado = Categoria::Booleano;
                }
                OperadorBinario::Diferente => {
                    self.emissor.ucomisd(1, 0);
                    self.emissor.setcc_reg8(Reg::Rax, Cond::P);
                    self.emissor.setcc_reg8(Reg::Rcx, Cond::Ne);
                    self.emissor.or_reg8_reg8(Reg::Rax, Reg::Rcx);
                    self.emissor.movzx_eax_al();
                    resultado = Categoria::Booleano;
                }
                OperadorBinario::Menor => {
                    // esquerda < direita  <=>  direita > esquerda
                    self.emissor.ucomisd(0, 1);
                    self.emitir_setcc_rax(Cond::A);
                    resultado = Categoria::Booleano;
                }
                OperadorBinario::MenorIgual => {
                    self.emissor.ucomisd(0, 1);
                    self.emitir_setcc_rax(Cond::Ae);
                    resultado = Categoria::Booleano;
                }
                OperadorBinario::Maior => {
                    self.emissor.ucomisd(1, 0);
                    self.emitir_setcc_rax(Cond::A);
                    resultado = Categoria::Booleano;
                }
                OperadorBinario::MaiorIgual => {
                    self.emissor.ucomisd(1, 0);
                    self.emitir_setcc_rax(Cond::Ae);
                    resultado = Categoria::Booleano;
                }
                outro => {
                    return Err(format!("operador {:?} não suportado para float em código nativo", outro));
                }
            }
        } else {
            // rax = direita; move para rcx; carrega esquerda em rax.
            self.emissor.mov_reg_reg(Reg::Rcx, Reg::Rax);
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot));
            match operador {
                OperadorBinario::Mais => {
                    self.emissor.add_reg_reg(Reg::Rax, Reg::Rcx);
                    resultado = Categoria::Inteiro;
                }
                OperadorBinario::Menos => {
                    self.emissor.sub_reg_reg(Reg::Rax, Reg::Rcx);
                    resultado = Categoria::Inteiro;
                }
                OperadorBinario::Vezes => {
                    self.emissor.imul_reg_reg(Reg::Rax, Reg::Rcx);
                    resultado = Categoria::Inteiro;
                }
                OperadorBinario::Divisao => {
                    // Divisão por zero inteira vira erro capturável (como na VM),
                    // em vez de SIGFPE.
                    self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
                    let rot_div_nz = self.emissor.rotulo_unico("div_nz");
                    let rot_div_zero = self.emissor.rotulo_unico("div_zero");
                    self.emissor.jcc_alvo(Cond::Ne, &rot_div_nz);
                    self.emitir_levantar_erro("Divisão por zero");
                    self.emissor.rotulo(&rot_div_zero);
                    self.emissor.rotulo(&rot_div_nz);
                    self.emissor.cqo();
                    self.emissor.idiv_reg(Reg::Rcx);
                    resultado = Categoria::Inteiro;
                }
                OperadorBinario::Modulo => {
                    self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
                    let rot_mod_nz = self.emissor.rotulo_unico("mod_nz");
                    let rot_mod_zero = self.emissor.rotulo_unico("mod_zero");
                    self.emissor.jcc_alvo(Cond::Ne, &rot_mod_nz);
                    self.emitir_levantar_erro("Divisão por zero");
                    self.emissor.rotulo(&rot_mod_zero);
                    self.emissor.rotulo(&rot_mod_nz);
                    self.emissor.cqo();
                    self.emissor.idiv_reg(Reg::Rcx);
                    self.emissor.mov_reg_reg(Reg::Rax, Reg::Rdx);
                    resultado = Categoria::Inteiro;
                }
                OperadorBinario::Igual
                | OperadorBinario::Diferente
                | OperadorBinario::Menor
                | OperadorBinario::Maior
                | OperadorBinario::MenorIgual
                | OperadorBinario::MaiorIgual => {
                    self.emissor.cmp_reg_reg(Reg::Rax, Reg::Rcx);
                    let cond = match operador {
                        OperadorBinario::Igual => Cond::E,
                        OperadorBinario::Diferente => Cond::Ne,
                        OperadorBinario::Menor => Cond::L,
                        OperadorBinario::Maior => Cond::G,
                        OperadorBinario::MenorIgual => Cond::Le,
                        OperadorBinario::MaiorIgual => Cond::Ge,
                        _ => unreachable!(),
                    };
                    self.emitir_setcc_rax(cond);
                    resultado = Categoria::Booleano;
                }
                outro => {
                    return Err(format!("operador {:?} não suportado em código nativo", outro));
                }
            }
        }
        self.slot_atual = marca;
        Ok(resultado)
    }

    fn compilar_if(
        &mut self,
        condicao: &Expressao,
        entao: &Bloco,
        senao: Option<&Bloco>,
    ) -> Result<Categoria, String> {
        let cat_cond = self.compilar_expressao(condicao)?;
        if cat_cond.eh_float() {
            return Err("condição de 'if' não pode ser float".to_string());
        }
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_senao = self.emissor.rotulo_unico("senao");
        let rot_fim = self.emissor.rotulo_unico("fim_if");
        self.emissor.jcc_alvo(Cond::E, &rot_senao);
        let cat_entao = self.compilar_bloco(entao)?;
        self.emissor.jmp_alvo(&rot_fim);
        self.emissor.rotulo(&rot_senao);
        let cat_senao = if let Some(bloco) = senao {
            self.compilar_bloco(bloco)?
        } else {
            self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
            Categoria::Unidade
        };
        self.emissor.rotulo(&rot_fim);
        if cat_entao != cat_senao {
            return Err(format!(
                "ramos de 'if' com tipos incompatíveis no código nativo: {:?} e {:?}",
                cat_entao, cat_senao
            ));
        }
        Ok(cat_entao)
    }

    /// `match sujeito { padrão => corpo, ... }`: replica a semântica da VM.
    /// Padrões suportados: literal inteiro, curinga `_` e identificador (liga o
    /// valor a uma variável local; o ramo corresponde se o valor for verdadeiro,
    /// igual à pilha da VM). Se nenhum ramo corresponder, o resultado é o
    /// próprio sujeito.
    fn compilar_match(
        &mut self,
        expressao: &Expressao,
        ramos: &[RamoMatch],
    ) -> Result<Categoria, String> {
        if ramos.is_empty() {
            return Err("'match' sem ramos não suportado em código nativo".to_string());
        }
        let cat_sujeito = self.compilar_expressao(expressao)?;
        if cat_sujeito.eh_float() {
            return Err("'match' sobre float não suportado em código nativo".to_string());
        }

        let marca = self.slot_atual;
        let slot_sujeito = self.novo_slot();
        let slot_resultado = self.novo_slot();
        self.armazenar_slot(slot_sujeito, cat_sujeito);
        // Valor quando nenhum ramo corresponde: o próprio sujeito.
        self.armazenar_slot(slot_resultado, cat_sujeito);

        let rot_fim = self.emissor.rotulo_unico("match_fim");
        let mut cat_resultado: Option<Categoria> = None;
        let mut vinculou_identificador = false;

        for (i, ramo) in ramos.iter().enumerate() {
            let rot_prox = self.emissor.rotulo_unico(&format!("match_prox_{}", i));

            match &ramo.padrao {
                Pattern::Literal(Literal::Inteiro(n)) => {
                    self.carregar_slot(slot_sujeito, cat_sujeito);
                    self.emissor.mov_reg_imm64(Reg::Rcx, *n as u64);
                    self.emissor.cmp_reg_reg(Reg::Rax, Reg::Rcx);
                    self.emissor.jcc_alvo(Cond::Ne, &rot_prox);
                }
                Pattern::Curinga => {}
                Pattern::Identificador(nome) => {
                    let slot = self.novo_slot();
                    self.carregar_slot(slot_sujeito, cat_sujeito);
                    self.armazenar_slot(slot, cat_sujeito);
                    self.escopos
                        .last_mut()
                        .ok_or_else(|| "escopo local ausente".to_string())?
                        .insert(nome.clone(), VarLocal { slot, categoria: cat_sujeito, structa: None, futuro_cat: None, celula: false, eh_closure: false, closure_ret: None, closure_async: false, isolate_ret: None });
                    // Ramo corresponde se o valor for verdadeiro (não zero).
                    self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
                    self.emissor.jcc_alvo(Cond::E, &rot_prox);
                    vinculou_identificador = true;
                }
                outro => {
                    return Err(format!(
                        "padrão de match não suportado em código nativo: {:?}",
                        outro
                    ))
                }
            }

            let cat_corpo = self.compilar_expressao(&ramo.corpo)?;
            match cat_resultado {
                None => cat_resultado = Some(cat_corpo),
                Some(c) if c == cat_corpo => {}
                Some(c) => {
                    return Err(format!(
                        "ramos de 'match' com tipos incompatíveis no código nativo: {:?} e {:?}",
                        c, cat_corpo
                    ))
                }
            }
            self.armazenar_slot(slot_resultado, cat_corpo);
            self.emissor.jmp_alvo(&rot_fim);
            self.emissor.rotulo(&rot_prox);
        }

        self.emissor.rotulo(&rot_fim);
        let cat = cat_resultado.unwrap_or(cat_sujeito);
        self.carregar_slot(slot_resultado, cat);
        // Reclama os slots temporários apenas se nenhum identificador foi vinculado.
        if !vinculou_identificador {
            self.slot_atual = marca;
        }
        Ok(cat)
    }

    /// `try { BLOCO } handle e => { H } else { S }`: erros levantados no
    /// BLOCO saltam para o handler (unwinding em tempo de compilação, mesmo
    /// frame); o intervalo de código do bloco também entra no registro
    /// global de tries (`__registro_tries`), que `_fib_error` consulta para
    /// capturar erros levantados em frames chamados a partir daqui
    /// (unwinding entre frames). Em sucesso, pula o handler. Sem `handle`,
    /// o `else` é o fallback de erro (como na VM); sem nenhum dos dois, o
    /// erro é engolido.
    fn compilar_try(
        &mut self,
        bloco: &Bloco,
        tratamentos: &[(Pattern, Bloco)],
        senao: &Option<Bloco>,
    ) -> Result<Categoria, String> {
        let handler_label = self.emissor.rotulo_unico("try_handler");
        let rot_fim = self.emissor.rotulo_unico("try_fim");
        let marca = self.slot_atual;
        let msg_slot = self.novo_slot();
        let slot_resultado = self.novo_slot();

        // Caminho de sucesso: compila o bloco com o try ativo. O intervalo
        // [rot_inicio, rot_fim_bloco) vai para o registro global de tries —
        // é o que `_fib_error` consulta para unwinding entre frames (um erro
        // num callee sem handler encontra este bloco pelo endereço de
        // retorno da chamada).
        let rot_inicio = self.emissor.rotulo_unico("try_ini");
        self.emissor.rotulo(&rot_inicio);
        self.pilha_tries.push(TryCtx { handler_label: handler_label.clone(), msg_slot });
        let cat_corpo = self.compilar_bloco(bloco)?;
        self.armazenar_slot(slot_resultado, cat_corpo);
        self.pilha_tries.pop();
        let rot_fim_bloco = self.emissor.rotulo_unico("try_fim_bloco");
        self.emissor.rotulo(&rot_fim_bloco);
        self.registro_tries.push(RegistroTry {
            inicio: rot_inicio,
            fim: rot_fim_bloco,
            handler: handler_label.clone(),
            msg_off: desloc_slot(msg_slot) as i64,
        });
        self.emissor.jmp_alvo(&rot_fim);

        // Caminho de erro: a mensagem está em msg_slot.
        self.emissor.rotulo(&handler_label);
        if let Some((padrao, handler_bloco)) = tratamentos.first() {
            if let Pattern::Identificador(nome) = padrao {
                // Vincula `e` à mensagem de erro.
                self.escopos.push(HashMap::new());
                self.escopos
                    .last_mut()
                    .ok_or_else(|| "escopo local ausente".to_string())?
                    .insert(
                        nome.clone(),
                        VarLocal { slot: msg_slot, categoria: Categoria::Texto, structa: None, futuro_cat: None, celula: false, eh_closure: false, closure_ret: None, closure_async: false, isolate_ret: None },
                    );
                let cat_h = self.compilar_bloco(handler_bloco)?;
                self.escopos.pop();
                self.armazenar_slot(slot_resultado, cat_h);
            } else {
                // Curinga/literal: descarta a mensagem.
                let cat_h = self.compilar_bloco(handler_bloco)?;
                self.armazenar_slot(slot_resultado, cat_h);
            }
        } else if let Some(senao_bloco) = senao {
            let cat_h = self.compilar_bloco(senao_bloco)?;
            self.armazenar_slot(slot_resultado, cat_h);
        }
        // Sem handler e sem `else`: erro engolido (cai no fim).

        self.emissor.rotulo(&rot_fim);
        self.carregar_slot(slot_resultado, cat_corpo);
        self.slot_atual = marca;
        Ok(cat_corpo)
    }

    /// `Nome { campo: valor, ... }`: aloca o struct no heap (`malloc`) e preenche
    /// os campos na ordem de declaração (campo i no offset i*8). Retorna o
    /// ponteiro da instância (Categoria::Ponteiro).
    fn compilar_construcao_struct(
        &mut self,
        nome: &str,
        campos: &[(String, Expressao)],
    ) -> Result<Categoria, String> {
        let layout = self
            .structs
            .get(nome)
            .cloned()
            .ok_or_else(|| format!("struct '{}' não definido em código nativo", nome))?;
        self.garantir_heap();
        let tam = (layout.len() * 8) as u32;
        let marca = self.slot_atual;
        let slot = self.novo_slot();
        // buf = malloc(tam), com pilha alinhada a 16 bytes.
        self.emissor.mov_reg_imm32(Reg::Rdi, tam);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_alloc");
        self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot), Reg::Rax);

        for (i, (campo_nome, cat)) in layout.iter().enumerate() {
            let (_, valor) = campos
                .iter()
                .find(|(n, _)| n == campo_nome)
                .ok_or_else(|| {
                    format!("struct '{}': campo '{}' não informado na construção", nome, campo_nome)
                })?;
            let cat_v = self.compilar_expressao(valor)?;
            if cat_v != *cat {
                return Err(format!(
                    "struct '{}': campo '{}' espera {:?}, recebeu {:?}",
                    nome, campo_nome, cat, cat_v
                ));
            }
            // [buf + i*8] = valor (rax para inteiros, xmm0 para floats)
            self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, desloc_slot(slot));
            if cat.eh_float() {
                self.emissor.movsd_mem_xmm(Reg::Rcx, (i * 8) as i32, 0);
            } else {
                self.emissor.mov_mem_reg(Reg::Rcx, (i * 8) as i32, Reg::Rax);
            }
        }

        // resultado = buf
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot));
        self.slot_atual = marca;
        Ok(Categoria::Ponteiro)
    }

    /// `obj.campo`: carrega o ponteiro da struct e lê o campo no offset fixo.
    fn compilar_campo(&mut self, objeto: &Expressao, campo: &str) -> Result<Categoria, String> {
        let (slot_ptr, cat_ptr, structa) = match objeto {
            Expressao::Identificador(nome) => {
                let var = self
                    .resolver_variavel(nome)
                    .ok_or_else(|| format!("variável '{}' não declarada", nome))?;
                let s = var.structa.clone().ok_or_else(|| {
                    format!("acesso a campo '{}': '{}' não é uma struct em código nativo", campo, nome)
                })?;
                self.carregar_slot(var.slot, var.categoria);
                (var.slot, var.categoria, s)
            }
            _ => {
                return Err(
                    "acesso a campo sobre expressão composta não suportado em código nativo"
                        .to_string(),
                )
            }
        };
        let _ = (slot_ptr, cat_ptr);
        let layout = self
            .structs
            .get(&structa)
            .cloned()
            .ok_or_else(|| format!("struct '{}' não definido", structa))?;
        let offset = layout
            .iter()
            .position(|(n, _)| n == campo)
            .ok_or_else(|| format!("struct '{}': campo '{}' inexistente", structa, campo))?;
        let cat = layout[offset].1;
        // Valor do campo: rax (inteiro) ou xmm0 (float).
        if cat.eh_float() {
            self.emissor.movsd_xmm_mem(0, Reg::Rax, (offset * 8) as i32);
        } else {
            self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, (offset * 8) as i32);
        }
        Ok(cat)
    }

    /// `[e1, e2, ...]`: aloca um "cabeçalho" de array no heap com layout
    /// `{ data_ptr, len, cap }` (24 bytes) mais um buffer de `n*8` bytes para os
    /// elementos (inteiros). Retorna o ponteiro do cabeçalho (Categoria::Ponteiro).
    fn compilar_construcao_array(
        &mut self,
        elementos: &[Expressao],
    ) -> Result<Categoria, String> {
        self.garantir_heap();
        let n = elementos.len();
        let marca = self.slot_atual;
        let slot_hdr = self.novo_slot();
        let slot_data = self.novo_slot();

        // header = malloc(24)
        self.emissor.mov_reg_imm32(Reg::Rdi, 24);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_alloc");
        self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_hdr), Reg::Rax);

        // data = malloc(n*8) (mínimo 8 para arrays vazios)
        let tam_data = if n == 0 { 8u32 } else { (n * 8) as u32 };
        self.emissor.mov_reg_imm32(Reg::Rdi, tam_data);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_alloc");
        self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_data), Reg::Rax);
        // header.data_ptr = data
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, desloc_slot(slot_hdr));
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rax);

        // Preenche os elementos: data[i*8] = valor.
        for (i, elem) in elementos.iter().enumerate() {
            let cat = self.compilar_expressao(elem)?;
            if cat.eh_float() {
                return Err("arrays de float ainda não suportados em código nativo".to_string());
            }
            self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, desloc_slot(slot_data));
            self.emissor.mov_mem_reg(Reg::Rcx, (i * 8) as i32, Reg::Rax);
        }

        // header.len = n; header.cap = n.
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, desloc_slot(slot_hdr));
        self.emissor.mov_reg_imm32(Reg::Rdx, n as u32);
        self.emissor.mov_mem_reg(Reg::Rcx, 8, Reg::Rdx);
        self.emissor.mov_mem_reg(Reg::Rcx, 16, Reg::Rdx);

        // resultado = header
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_hdr));
        self.slot_atual = marca;
        Ok(Categoria::Ponteiro)
    }

    /// `arr[i]`: lê o i-ésimo elemento (inteiro) do array. `objeto` deve ser um
    /// ponteiro de cabeçalho de array; `indice`, um inteiro.
    fn compilar_indexacao(
        &mut self,
        objeto: &Expressao,
        indice: &Expressao,
    ) -> Result<Categoria, String> {
        let cat_obj = self.compilar_expressao(objeto)?;
        if cat_obj != Categoria::Ponteiro {
            return Err("indexação requer um array em código nativo".to_string());
        }
        let marca = self.slot_atual;
        let slot_hdr = self.novo_slot();
        // guarda o ponteiro do cabeçalho
        self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot_hdr), Reg::Rax);

        let cat_idx = self.compilar_expressao(indice)?;
        if cat_idx.eh_float() {
            return Err("índice de array deve ser inteiro".to_string());
        }
        // rcx = indice
        self.emissor.mov_reg_reg(Reg::Rcx, Reg::Rax);

        // Verificação de limites (erro capturável, como na VM): 0 <= indice < len.
        let rot_oob = self.emissor.rotulo_unico("idx_oob");
        let rot_ok = self.emissor.rotulo_unico("idx_ok");
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::S, &rot_oob); // índice negativo
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_hdr));
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 8); // rax = len
        self.emissor.cmp_reg_reg(Reg::Rcx, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ge, &rot_oob); // índice >= len
        self.emissor.jmp_alvo(&rot_ok);
        self.emissor.rotulo(&rot_oob);
        self.emitir_levantar_erro("Índice de array fora dos limites");
        self.emissor.rotulo(&rot_ok);

        // rax = data_ptr = [header + 0]
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, desloc_slot(slot_hdr));
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        // rdx = indice * 8; rax += rdx; rax = [rax]
        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rcx);
        self.emissor.shl_reg_imm8(Reg::Rdx, 3);
        self.emissor.add_reg_reg(Reg::Rax, Reg::Rdx);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);

        self.slot_atual = marca;
        Ok(Categoria::Inteiro)
    }

    // --------- Rotinas nativas (syscalls Linux diretas) ---------

    fn rotulo_auxiliar(&mut self, nome: &str) {
        self.emissor.rotulo(nome);
        self.rotinas_auxiliares.push(nome.to_string());
    }

    /// Registra um símbolo externo (ex: `malloc`) para gerar stub PLT /
    /// `__la_symbol_ptr` quando o programa o utiliza.
    fn garantir_externo(&mut self, nome: &str) {
        if self.externas_indice.contains_key(nome) {
            return;
        }
        let idx = self.externas.len();
        self.externas.push(ExternoNativo { nome: nome.to_string() });
        self.externas_indice.insert(nome.to_string(), idx);
    }

    // --------- Globais do runtime de corotinas/canais (no BSS) ---------

    /// Layout dos globais (offsets relativos à base reservada no BSS).
    const G_FUTUROS: usize = 0; // 1024 × 32: {valor_int, valor_float, done, aguardador}
    const G_FUTUROS_TAM: usize = Self::G_FUTUROS + 1024 * 32;
    const G_FILA: usize = Self::G_FUTUROS_TAM + 8; // 256 × 8 (coro ptrs)
    const G_FILA_INI: usize = Self::G_FILA + 256 * 8;
    const G_FILA_TAM: usize = Self::G_FILA_INI + 8;
    const G_CORO_ATUAL: usize = Self::G_FILA_TAM + 8;
    const G_CTX_AGEND: usize = Self::G_CORO_ATUAL + 8; // 64 bytes (Contexto)
    const G_VIVAS: usize = Self::G_CTX_AGEND + 64;
    const G_CORO_PRINC: usize = Self::G_VIVAS + 8;
    const G_FN_PEND: usize = Self::G_CORO_PRINC + 8;
    const G_INICIALIZADO: usize = Self::G_FN_PEND + 8;
    /// Env da corrotina async (v0.29.0): ponteiro do env `{n, células}` da
    /// closure async (0 nas funções nomeadas) — o trampolim restaura r10
    /// antes da chamada (o corpo da closure lê o env de r10).
    const G_FN_ENV: usize = Self::G_INICIALIZADO + 8;
    const BSS_ASYNC_TAM: usize = Self::G_FN_ENV + 8;

    // --------- Pool de corrotinas (v0.30.0) — globais compartilhados ---------
    //
    // Corrotinas de nível main rodam num POOL (fila global com spinlock):
    // o main thread é o worker 0 (wait-loop no ctx do agendador do main) e
    // workers adicionais (threads clone/pthread) desenfileiram da MESMA
    // fila. Isolates mantêm o escalonamento local (bloco r15) — unidade de
    // paralelismo, corrotinas dentro dele são cooperativas. A tabela de
    // futuros do main (G_FUTUROS do bloco main) vira global: o lock
    // F_LOCK a protege (trampolim em qualquer thread conclui um futuro).
    const P_LOCK: usize = 0; // spinlock do anel pronto
    const P_INI: usize = 8;
    const P_TAM: usize = 16;
    const P_SLOTS: usize = 24; // POOL_RING × 8 (ponteiros de corotina)
    const POOL_RING: usize = 4096;
    const P_VIVAS: usize = Self::P_SLOTS + Self::POOL_RING * 8; // corrotinas vivas do pool
    const F_LOCK: usize = Self::P_VIVAS + 8; // spinlock da tabela de futuros do main
    const DRAIN: usize = Self::F_LOCK + 8; // aguardar_todas pendente (main)
    const SHUTDOWN: usize = Self::DRAIN + 8; // flag de saída (workers ELF)
    /// Wake do main_coro (v0.30.0): o contexto salvo da main só pode retomar
    /// na thread do main (o exit dela não pode correr num worker). Wakes do
    /// main_coro (futuro concluído / rendezvous de canal) vão para cá em vez
    /// do anel; o wait-loop (worker 0) consome. Store/load simples (TSO).
    const WAKE: usize = Self::SHUTDOWN + 8;
    const POOL_TAM: usize = Self::WAKE + 8;
    /// Workers do pool criados na entrada da main (v0.30.0 Etapa 2) — além
    /// do worker 0 (a própria main thread, rodando o wait-loop).
    const POOL_WORKERS: usize = 3;

    /// Frame da corotina (v0.30.0): 224 bytes — ctx(0..64), fn@64, gpr@72,
    /// fpr@120, stack_ptr@184, futuro_id@200, env@208, loop_ctx@216 (para
    /// onde o trampolim devolve o controle: o ctx do loop de quem
    /// desenfileirou — wait-loop do main, worker ou agendador do isolate).
    const CORO_FRAME_TAM: usize = 224;
    const LOOP_CTX_OFF: usize = 216;

    /// Tamanho do contexto salvo (8 registradores callee-saved + rsp + rip).
    const CTX_TAM: usize = 64;

    /// Garante a área de globais no BSS (alocada uma única vez): bloco do
    /// escalonador (por r15) + região do pool (compartilhada, v0.30.0).
    fn garantir_globais_async(&mut self) {
        if self.bss_async_base.is_none() {
            let base = self.tamanho_bss as usize;
            self.tamanho_bss = (base + Self::BSS_ASYNC_TAM + 16) as u64;
            self.bss_async_base = Some(base);
            let pbase = self.tamanho_bss as usize;
            self.tamanho_bss = (pbase + Self::POOL_TAM + 16) as u64;
            self.bss_pool_base = Some(pbase);
        }
    }

    /// Carrega em `reg` o endereço de um global do pool (BSS compartilhado).
    fn emitir_pool_global(&mut self, reg: Reg, offset_const: usize) {
        let base = self
            .bss_pool_base
            .expect("pool de corrotinas não alocado");
        let pos = self.emissor.mov_reg_imm64_placeholder(reg);
        self.emissor
            .fixups
            .push(Fixup::BssImm { pos, offset: base + offset_const });
    }

    /// Adquire o spinlock do pool (`off` = P_LOCK ou F_LOCK). Clobbera
    /// rax/r11 — chamadores guardam valores vivos.
    fn emitir_lock_pool(&mut self, off: usize) {
        self.emitir_pool_global(Reg::R11, off);
        let rot_try = self.emissor.rotulo_unico("plock_try");
        let rot_pause = self.emissor.rotulo_unico("plock_pause");
        let rot_ok = self.emissor.rotulo_unico("plock_ok");
        self.emissor.rotulo(&rot_try);
        self.emissor.mov_reg_imm32(Reg::Rax, 1);
        self.emissor.lock_xchg_mem64(Reg::R11, 0);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ne, &rot_pause);
        self.emissor.jmp_alvo(&rot_ok);
        self.emissor.rotulo(&rot_pause);
        self.emissor.pause();
        self.emissor.jmp_alvo(&rot_try);
        self.emissor.rotulo(&rot_ok);
    }

    /// Solta o spinlock do pool (store release — TSO do x86-64).
    fn emitir_unlock_pool(&mut self, off: usize) {
        self.emitir_pool_global(Reg::R11, off);
        self.emissor.mov_mem_imm32(Reg::R11, 0, 0);
    }

    /// Carrega em `reg` o endereço absoluto de um global do runtime.
    fn emitir_global(&mut self, reg: Reg, offset_const: usize) {
        let base = self
            .bss_async_base
            .expect("globais de corotinas não alocadas");
        let pos = self.emissor.mov_reg_imm64_placeholder(reg);
        self.emissor
            .fixups
            .push(Fixup::BssImm { pos, offset: base + offset_const });
    }

    /// Carrega em `reg` o endereço de um global do escalonador (v0.26.0):
    /// `[r15 + offset]`. r15 guarda a base do estado de escalonamento
    /// corrente — o BSS do main ou o bloco por isolate — e é salvo/restaurado
    /// na troca de contexto (ctx[40]), então corrotinas e isolates acessam
    /// suas próprias filas/futuros/contextos (corrotinas DENTRO de isolates
    /// são suportadas desde a v0.26.0).
    fn emitir_sched(&mut self, reg: Reg, offset_const: usize) {
        self.emissor.lea(reg, Reg::R15, offset_const as i32);
    }

    // --------- Heap (bump allocator freestanding) ---------

    /// Offsets dos globais do heap dentro do BSS: [top, end].
    const HEAP_TOP: usize = 0;
    const HEAP_END: usize = 8;
    // Paralelismo real (v0.24.0): contagem de isolates vivos, spinlock global
    // de canais/registr e registro de pilhas de isolates (máx 64, 24 bytes
    // cada: {lo, hi, ctx}) — a detecção de "estou num isolate" compara o rsp
    // corrente com esses intervalos.
    const HEAP_VIVOS: usize = 16;
    const HEAP_LOCK: usize = 24;
    const HEAP_ISO_COUNT: usize = 32;
    const HEAP_ISO_REGS: usize = 40;
    const MAX_ISOLATES: usize = 64;
    const HEAP_TAM: usize = 40 + Self::MAX_ISOLATES * 24;
    /// Tamanho da região mmap do heap (64 MiB).
    const HEAP_SIZE: u64 = 64 * 1024 * 1024;

    /// Reserva `n` bytes no BSS e retorna o offset relativo ao início do BSS.
    fn reservar_bss(&mut self, n: usize) -> usize {
        let base = self.tamanho_bss as usize;
        self.tamanho_bss = (base + n + 16) as u64;
        base
    }

    /// Garante os globais do heap no BSS (alocados uma única vez).
    fn garantir_heap(&mut self) {
        if self.bss_heap_base.is_none() {
            self.bss_heap_base = Some(self.reservar_bss(Self::HEAP_TAM));
            self.usou_heap = true;
        }
    }

    // --------- Spinlock global de canais/isolates (v0.24.0) ---------

    /// Adquire o spinlock global (seção crítica curta: operações de buffer
    /// de canal e registro de isolates). Clobbera rax/r10/r11 — chamadores
    /// guardam valores vivos antes. Nunca é segurado através de suspensão de
    /// corrotina nem de `nanosleep` (o recv em polling solta entre tentativas).
    fn emitir_lock_canais(&mut self) {
        self.emitir_heap_global(Reg::R11, Self::HEAP_LOCK); // r11 = &lock
        let rot_try = self.emissor.rotulo_unico("lock_try");
        let rot_pause = self.emissor.rotulo_unico("lock_pause");
        let rot_ok = self.emissor.rotulo_unico("lock_ok");
        self.emissor.rotulo(&rot_try);
        self.emissor.mov_reg_imm32(Reg::Rax, 1); // rax = novo valor
        self.emissor.lock_xchg_mem64(Reg::R11, 0); // rax = valor antigo
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ne, &rot_pause); // antigo != 0: ocupado
        self.emissor.jmp_alvo(&rot_ok);
        self.emissor.rotulo(&rot_pause);
        self.emissor.pause();
        self.emissor.jmp_alvo(&rot_try);
        self.emissor.rotulo(&rot_ok);
    }

    /// Solta o spinlock global (store release — TSO do x86-64). Só clobbera
    /// r11: o valor de retorno do receptor vive em rax no ponto do unlock.
    fn emitir_unlock_canais(&mut self) {
        self.emitir_heap_global(Reg::R11, Self::HEAP_LOCK);
        self.emissor.mov_mem_imm32(Reg::R11, 0, 0); // [lock] = 0
    }

    /// Carrega em `reg` o endereço de um global do heap (BSS).
    fn emitir_heap_global(&mut self, reg: Reg, off: usize) {
        let base = self
            .bss_heap_base
            .expect("globais do heap não alocados");
        let pos = self.emissor.mov_reg_imm64_placeholder(reg);
        self.emissor
            .fixups
            .push(Fixup::BssImm { pos, offset: base + off });
    }

    /// Carrega em `reg` o endereço absoluto de um rótulo de código.
    fn emitir_endereco_rotulo(&mut self, reg: Reg, alvo: &str) {
        let pos = self.emissor.mov_reg_imm64_placeholder(reg);
        self.emissor
            .fixups
            .push(Fixup::CodeImm { pos, alvo: alvo.to_string() });
    }

    /// `await futuro`: suspende a corotina até o futuro concluir e devolve o
    /// valor (mesma semântica do `Suspender` da VM).
    fn emitir_await(&mut self, inner: &Expressao) -> Result<Categoria, String> {
        self.usou_async = true;
        self.garantir_globais_async();
        self.garantir_heap();
        let cat = match inner {
            Expressao::Identificador(n) => {
                self.resolver_variavel(n).and_then(|v| v.futuro_cat)
            }
            Expressao::Chamada { funcao, .. } => match funcao.as_ref() {
                Expressao::Identificador(n) => self
                    .funcoes
                    .get(n)
                    .filter(|a| a.assincrona)
                    .and_then(|a| self.categoria_de_tipo(&a.retorno).ok())
                    .or_else(|| {
                        // v0.29.0: closure async — a categoria de retorno do
                        // alvo (VarLocal.closure_ret).
                        self.resolver_variavel(n).and_then(|v| {
                            if v.eh_closure && v.closure_async {
                                v.closure_ret
                            } else {
                                None
                            }
                        })
                    }),
                _ => None,
            },
            _ => None,
        }
        .unwrap_or(Categoria::Inteiro);
        let _ = self.compilar_expressao(inner)?; // id do futuro em rax
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.call_alvo("_fib_await");
        Ok(cat)
    }

    /// Levanta um erro capturável com a mensagem `msg` (iguais às mensagens da
    /// VM). Com um `try` ativo no escopo, emite o salto direto ao handler
    /// (unwinding em tempo de compilação, mesmo frame); sem `try` ativo,
    /// chama `_fib_error`, que procura handlers nos frames chamadores
    /// (unwinding entre frames) e, sem handler na cadeia, cai em
    /// `_fib_abort` — encerrando o programa com a mensagem (como a VM).
    fn emitir_levantar_erro(&mut self, msg: &str) {
        if let Some(ctx) = self.pilha_tries.last() {
            let handler = ctx.handler_label.clone();
            let msg_slot = ctx.msg_slot;
            self.emitir_string_ptr(Reg::Rax, msg);
            self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(msg_slot), Reg::Rax);
            self.emissor.jmp_alvo(&handler);
        } else {
            self.precisa_abort = true;
            self.emitir_string_ptr(Reg::Rax, msg);
            self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
            self.emissor.call_alvo("_fib_error");
        }
    }

    /// Converte o valor em `rax` (conforme `cat`) para uma string C em `rax`,
    /// replicando `valor_para_texto_concat` da VM. Float/Unit dão erro claro.
    fn converter_para_texto(&mut self, cat: Categoria) -> Result<(), String> {
        match cat {
            Categoria::Texto => Ok(()), // já é ponteiro para string
            Categoria::Inteiro => {
                self.garantir_heap();
                // O valor está em rax; _int_para_string espera o argumento em rdi.
                self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
                self.emissor.call_alvo("_int_para_string");
                Ok(())
            }
            Categoria::Booleano => {
                // 0 → "false", não-zero → "true" (strings estáticas em rodata).
                let rot_t = self.emissor.rotulo_unico("conv_bool_t");
                let rot_f = self.emissor.rotulo_unico("conv_bool_f");
                let rot_fim = self.emissor.rotulo_unico("conv_bool_fim");
                self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
                self.emissor.jcc_alvo(Cond::E, &rot_f);
                self.emitir_string_ptr(Reg::Rax, "true");
                self.emissor.jmp_alvo(&rot_fim);
                self.emissor.rotulo(&rot_f);
                self.emitir_string_ptr(Reg::Rax, "false");
                self.emissor.rotulo(&rot_fim);
                Ok(())
            }
            Categoria::Caractere => {
                // rax = código do char → malloc(2), [buf]=char, [buf+1]=0.
                self.garantir_heap();
                let marca = self.slot_atual;
                let slot = self.novo_slot();
                self.emissor.mov_mem_reg(Reg::Rbp, desloc_slot(slot), Reg::Rax);
                self.emissor.mov_reg_imm32(Reg::Rdi, 2);
                self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
                self.emissor.call_alvo("_fib_alloc");
                self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, desloc_slot(slot));
                self.emissor.mov_mem8_reg(Reg::Rax, 0, Reg::Rcx);
                self.emissor.mov_mem8_imm(Reg::Rax, 1, 0);
                self.slot_atual = marca;
                Ok(())
            }
            Categoria::Ponteiro => {
                // Nulo é representado como ponteiro 0 → "null".
                self.emitir_string_ptr(Reg::Rax, "null");
                Ok(())
            }
            Categoria::Flutuante => {
                // O valor está em xmm0; _float_para_string devolve a string em rax.
                self.garantir_heap();
                self.usou_float_para_string = true;
                self.emissor.call_alvo("_float_para_string");
                Ok(())
            }
            Categoria::Unidade => Err(
                "concatenação de Unit com texto não suportada em código nativo".to_string(),
            ),
        }
    }

    /// `_int_para_string(rdi = i64) -> rax = *char`: decimal com sinal, NUL
    /// terminado, alocado com `malloc` (casa com `Inteiro.to_string()` da VM).
    fn emitir_rotina_int_para_string(&mut self) {
        self.rotulo_auxiliar("_int_para_string");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x30]); // sub rsp, 48
        // Slots: [rbp-8]=valor original, [rbp-16]=buf, [rbp-24]=count, [rbp-32]=len
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rdi);

        // |valor| em rax; conta dígitos em rcx.
        self.emissor.mov_reg_reg(Reg::Rax, Reg::Rdi);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_pos = self.emissor.rotulo_unico("ips_pos");
        self.emissor.jcc_alvo(Cond::Ns, &rot_pos);
        self.emissor.neg_reg(Reg::Rax);
        self.emissor.rotulo(&rot_pos);
        self.emissor.xor_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.mov_reg_reg(Reg::R8, Reg::Rax); // cópia para contar
        let rot_zero = self.emissor.rotulo_unico("ips_zero");
        let rot_contar = self.emissor.rotulo_unico("ips_contar");
        let rot_contar_fim = self.emissor.rotulo_unico("ips_contar_fim");
        self.emissor.test_reg_reg(Reg::R8, Reg::R8);
        self.emissor.jcc_alvo(Cond::E, &rot_zero);
        self.emissor.mov_reg_imm32(Reg::R10, 10);
        self.emissor.rotulo(&rot_contar);
        self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.div_reg(Reg::R10);
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ne, &rot_contar);
        self.emissor.jmp_alvo(&rot_contar_fim);
        self.emissor.rotulo(&rot_zero);
        self.emissor.mov_reg_imm32(Reg::Rcx, 1);
        self.emissor.rotulo(&rot_contar_fim);
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rcx); // count

        // len = count + (valor < 0 ? 1 : 0)
        self.emissor.mov_reg_reg(Reg::Rax, Reg::Rdi);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_sem_sinal = self.emissor.rotulo_unico("ips_sem_sinal");
        self.emissor.jcc_alvo(Cond::Ns, &rot_sem_sinal);
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.rotulo(&rot_sem_sinal);
        self.emissor.mov_mem_reg(Reg::Rbp, -32, Reg::Rcx); // len

        // buf = malloc(len + 1)
        self.emissor.mov_reg_reg(Reg::Rax, Reg::Rcx);
        self.emissor.inc_reg(Reg::Rax);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_alloc");
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rax); // buf

        // rsi = buf + len; reconstrói |valor| e escreve dígitos de trás para frente.
        // (recarrega o valor de [rbp-8]: malloc clobbera rdi.)
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, -16);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -32);
        self.emissor.add_reg_reg(Reg::Rsi, Reg::Rax); // rsi = buf + len
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -8);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_neg2 = self.emissor.rotulo_unico("ips_neg2");
        self.emissor.jcc_alvo(Cond::Ns, &rot_neg2);
        self.emissor.neg_reg(Reg::Rax);
        self.emissor.rotulo(&rot_neg2);
        self.emissor.mov_reg_imm32(Reg::R10, 10);
        let rot_dig = self.emissor.rotulo_unico("ips_dig");
        self.emissor.rotulo(&rot_dig);
        self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.div_reg(Reg::R10);
        self.emissor.add_reg8_imm8(Reg::Rdx, b'0');
        self.emissor.dec_reg(Reg::Rsi);
        self.emissor.mov_mem8_reg(Reg::Rsi, 0, Reg::Rdx);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ne, &rot_dig);
        // sinal (recarrega o valor de [rbp-8])
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -8);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_sem_sinal2 = self.emissor.rotulo_unico("ips_sem_sinal2");
        self.emissor.jcc_alvo(Cond::Ns, &rot_sem_sinal2);
        self.emissor.dec_reg(Reg::Rsi);
        self.emissor.mov_mem8_imm(Reg::Rsi, 0, b'-');
        self.emissor.rotulo(&rot_sem_sinal2);
        // NUL em buf + len
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -16);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -32);
        self.emissor.add_reg_reg(Reg::Rax, Reg::Rcx);
        self.emissor.mov_mem8_imm(Reg::Rax, 0, 0);
        // retorna buf
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -16);
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_str_concat(rdi=a, rsi=b) -> rax`: concatena duas strings C
    /// (NUL-terminadas) alocando o resultado com `malloc`. Usado pelo operador
    /// `+` em texto no código nativo.
    fn emitir_rotina_str_concat(&mut self) {
        self.rotulo_auxiliar("_str_concat");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x30]); // sub rsp, 48
        // Slots: [rbp-8]=a, [rbp-16]=b, [rbp-24]=len_a, [rbp-32]=total, [rbp-40]=buf
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rdi);
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rsi);

        let rot_la = self.emissor.rotulo_unico("sc_la");
        let rot_la_fim = self.emissor.rotulo_unico("sc_la_fim");
        let rot_lb = self.emissor.rotulo_unico("sc_lb");
        let rot_lb_fim = self.emissor.rotulo_unico("sc_lb_fim");
        let rot_cp = self.emissor.rotulo_unico("sc_cp");
        let rot_cp_fim = self.emissor.rotulo_unico("sc_cp_fim");
        let rot_cb = self.emissor.rotulo_unico("sc_cb");
        let rot_cb_fim = self.emissor.rotulo_unico("sc_cb_fim");

        // len_a: conta bytes até o NUL.
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -8);
        self.emissor.xor_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.rotulo(&rot_la);
        self.emissor.movzx8_reg_mem(Reg::Rax, Reg::Rdi, 0);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::E, &rot_la_fim);
        self.emissor.inc_reg(Reg::Rdi);
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.jmp_alvo(&rot_la);
        self.emissor.rotulo(&rot_la_fim);
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rcx);

        // len_b.
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -16);
        self.emissor.xor_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.rotulo(&rot_lb);
        self.emissor.movzx8_reg_mem(Reg::Rax, Reg::Rdi, 0);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::E, &rot_lb_fim);
        self.emissor.inc_reg(Reg::Rdi);
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.jmp_alvo(&rot_lb);
        self.emissor.rotulo(&rot_lb_fim);

        // total = len_a + len_b + 1.
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, -24);
        self.emissor.add_reg_reg(Reg::Rcx, Reg::Rdx);
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.mov_mem_reg(Reg::Rbp, -32, Reg::Rcx);

        // buf = malloc(total), com pilha alinhada a 16 bytes.
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rcx);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_alloc");
        self.emissor.mov_mem_reg(Reg::Rbp, -40, Reg::Rax);

        // Copia `a` para `buf`.
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -40);
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, -8);
        self.emissor.rotulo(&rot_cp);
        self.emissor.movzx8_reg_mem(Reg::Rdx, Reg::Rsi, 0);
        self.emissor.mov_mem8_reg(Reg::Rdi, 0, Reg::Rdx);
        self.emissor.test_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.jcc_alvo(Cond::E, &rot_cp_fim);
        self.emissor.inc_reg(Reg::Rdi);
        self.emissor.inc_reg(Reg::Rsi);
        self.emissor.jmp_alvo(&rot_cp);
        self.emissor.rotulo(&rot_cp_fim);

        // Anexa `b` em `buf + len_a`.
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -40);
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, -24);
        self.emissor.add_reg_reg(Reg::Rdi, Reg::Rdx);
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, -16);
        self.emissor.rotulo(&rot_cb);
        self.emissor.movzx8_reg_mem(Reg::Rdx, Reg::Rsi, 0);
        self.emissor.mov_mem8_reg(Reg::Rdi, 0, Reg::Rdx);
        self.emissor.test_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.jcc_alvo(Cond::E, &rot_cb_fim);
        self.emissor.inc_reg(Reg::Rdi);
        self.emissor.inc_reg(Reg::Rsi);
        self.emissor.jmp_alvo(&rot_cb);
        self.emissor.rotulo(&rot_cb_fim);

        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -40);
        self.emissor.leave();
        self.emissor.ret();
    }

    fn emitir_rotinas_auxiliares(&mut self) {
        self.emitir_rotina_print_int();
        self.emitir_rotina_print_string();
        self.emitir_rotina_print_char();
        self.emitir_rotina_print_newline();
        self.emitir_rotina_print_bool();
        self.emitir_rotina_print_float();
        // `_str_concat`/`_int_para_string` só existem se o programa usou
        // concatenação/conversões (usa o heap).
        if self.usou_heap {
            self.emitir_rotina_str_concat();
            self.emitir_rotina_int_para_string();
        }
        if self.usou_array_empurrar {
            self.emitir_rotina_array_empurrar();
        }
        if self.usou_float_para_string {
            self.emitir_rotina_float_para_string();
            self.emitir_rotina_frac_para_string();
        }
        if self.usou_async {
            self.emitir_rotina_trocar_contexto();
            self.emitir_rotina_enfileirar();
            self.emitir_rotina_inicializar_agendador();
            self.emitir_rotina_loop_agendador();
            self.emitir_rotina_await();
            self.emitir_rotina_nova_corotina();
            self.emitir_rotina_coro_trampolim();
            self.emitir_rotina_aguardar_todas();
            // v0.30.0: pool de corrotinas — dequeue global, wait-loop do
            // main (worker 0) e workers adicionais (threads).
            self.emitir_rotina_pool_dequeue();
            self.emitir_rotina_wait_loop();
            self.emitir_rotina_worker_thread();
        }
        // v0.30.0: a main chama _fib_pool_start sempre (stub `ret` em
        // programas sem async — o pré-passo já resolveu usou_async).
        self.emitir_rotina_pool_start();
        if self.usou_canais || self.usou_spawn {
            self.emitir_rotina_is_current_isolate();
        }
        if self.usou_canais {
            self.emitir_rotina_canal_novo();
            self.emitir_rotina_canal_enviar();
            self.emitir_rotina_canal_receber();
        }
        if self.usou_spawn {
            self.emitir_stubs_isolates();
        }
        if self.usou_heap && self.formato == FormatoObjeto::Elf64 {
            self.emitir_rotina_heap_init();
            self.emitir_rotina_fib_alloc();
            self.emitir_rotina_fib_calloc();
        }
        // `_fib_abort` é sempre emitido: `_fib_error` (unwinding entre
        // frames) cai nele quando nenhum handler encontra o erro.
        self.emitir_rotina_fib_abort();
        // Unwinding entre frames: `_fib_error` + registro de blocos try
        // (sempre emitidos — sites de erro sem `try` no frame chamam
        // `_fib_error`, que procura handlers nos chamadores).
        self.emitir_rotina_fib_error();
        self.emitir_registro_tries();
        self.emitir_rotina_sys_write();
        self.emitir_rotina_sys_read();
        self.emitir_rotina_sys_exit();
        self.emitir_rotina_sys_open();
        self.emitir_rotina_sys_close();
        self.emitir_rotina_sys_mmap();
        self.emitir_rotina_sys_munmap();
    }

    /// Rotinas auxiliares para macOS: usam chamadas externas (write, exit)
    /// em vez de syscalls diretas Linux.
    fn emitir_rotinas_auxiliares_macos(&mut self) {
        self.emitir_rotina_print_int_macos();
        self.emitir_rotina_print_string_macos();
        self.emitir_rotina_print_char_macos();
        self.emitir_rotina_print_newline_macos();
        self.emitir_rotina_print_bool_macos();
        self.emitir_rotina_print_float_macos();
        // `_str_concat`/`_int_para_string` só existem se o programa usou
        // concatenação/conversões (usa o heap).
        if self.usou_heap {
            self.emitir_rotina_str_concat();
            self.emitir_rotina_int_para_string();
        }
        if self.usou_array_empurrar {
            self.emitir_rotina_array_empurrar();
        }
        if self.usou_float_para_string {
            self.emitir_rotina_float_para_string();
            self.emitir_rotina_frac_para_string();
        }
        if self.usou_async {
            self.emitir_rotina_trocar_contexto();
            self.emitir_rotina_enfileirar();
            self.emitir_rotina_inicializar_agendador();
            self.emitir_rotina_loop_agendador();
            self.emitir_rotina_await();
            self.emitir_rotina_nova_corotina();
            self.emitir_rotina_coro_trampolim();
            self.emitir_rotina_aguardar_todas();
            // v0.30.0: pool de corrotinas — dequeue global, wait-loop do
            // main (worker 0) e workers adicionais (threads).
            self.emitir_rotina_pool_dequeue();
            self.emitir_rotina_wait_loop();
            self.emitir_rotina_worker_thread();
        }
        // v0.30.0: a main chama _fib_pool_start sempre (stub `ret` em
        // programas sem async — o pré-passo já resolveu usou_async).
        self.emitir_rotina_pool_start();
        if self.usou_canais || self.usou_spawn {
            self.emitir_rotina_is_current_isolate();
        }
        if self.usou_canais {
            self.emitir_rotina_canal_novo();
            self.emitir_rotina_canal_enviar();
            self.emitir_rotina_canal_receber();
        }
        if self.usou_spawn {
            self.emitir_stubs_isolates();
        }
        if self.usou_heap {
            self.emitir_rotina_fib_alloc();
            self.emitir_rotina_fib_calloc();
        }
        // `_fib_abort` é sempre emitido (referenciado por `_fib_error`).
        self.emitir_rotina_fib_abort();
        // Unwinding entre frames: `_fib_error` + registro de blocos try.
        self.emitir_rotina_fib_error();
        self.emitir_registro_tries();
        self.emitir_rotina_sys_write_macos();
        self.emitir_rotina_sys_exit_macos();
    }

    /// `_print_int`: imprime o inteiro sinalizado em `rdi` em decimal usando
    /// apenas a syscall `write` (fd 1). Suporta inclusive `i64::MIN`.
    fn emitir_rotina_print_int(&mut self) {
        self.rotulo_auxiliar("_print_int");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32
        self.emissor.mov_reg_reg(Reg::Rax, Reg::Rdi);
        self.emissor.xor_reg_reg(Reg::R8, Reg::R8);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_pos = self.emissor.rotulo_unico("int_pos");
        self.emissor.jcc_alvo(Cond::Ns, &rot_pos);
        self.emissor.neg_reg(Reg::Rax);
        self.emissor.mov_reg_imm32(Reg::R8, 1);
        self.emissor.rotulo(&rot_pos);

        self.emissor.lea(Reg::Rsi, Reg::Rbp, -1);
        self.emissor.mov_reg_imm32(Reg::R10, 10);
        self.emissor.xor_reg_reg(Reg::Rcx, Reg::Rcx);
        let rot_loop = self.emissor.rotulo_unico("int_loop");
        let rot_sem_sinal = self.emissor.rotulo_unico("int_sem_sinal");
        self.emissor.rotulo(&rot_loop);
        self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.div_reg(Reg::R10);
        self.emissor.add_reg8_imm8(Reg::Rdx, b'0');
        self.emissor.dec_reg(Reg::Rsi);
        self.emissor.mov_mem8_reg(Reg::Rsi, 0, Reg::Rdx);
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ne, &rot_loop);

        self.emissor.test_reg_reg(Reg::R8, Reg::R8);
        self.emissor.jcc_alvo(Cond::E, &rot_sem_sinal);
        self.emissor.dec_reg(Reg::Rsi);
        self.emissor.mov_mem8_imm(Reg::Rsi, 0, b'-');
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.rotulo(&rot_sem_sinal);

        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rcx);
        if self.formato == FormatoObjeto::Macho64 {
            self.emissor.mov_reg_imm64(Reg::Rax, Self::SYSCALL_BASE_MACOS + 4); // SYS_write
            self.emissor.mov_reg_reg(Reg::R10, Reg::Rdx);
            self.emissor.mov_reg_imm32(Reg::Rdi, 1);
            self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rsi);
        } else {
            self.emissor.mov_reg_imm32(Reg::Rax, 1);
            self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        }
        self.emissor.syscall();
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_print_string`: imprime string C terminada em NUL apontada por `rdi`.
    fn emitir_rotina_print_string(&mut self) {
        self.rotulo_auxiliar("_print_string");
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rdi);
        self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
        let rot_loop = self.emissor.rotulo_unico("str_loop");
        let rot_fim = self.emissor.rotulo_unico("str_fim");
        self.emissor.rotulo(&rot_loop);
        self.emissor.cmp_mem8_sib_imm8(Reg::Rsi, Reg::Rdx, 0);
        self.emissor.jcc_alvo(Cond::E, &rot_fim);
        self.emissor.inc_reg(Reg::Rdx);
        self.emissor.jmp_alvo(&rot_loop);
        self.emissor.rotulo(&rot_fim);
        if self.formato == FormatoObjeto::Macho64 {
            self.emissor.mov_reg_imm64(Reg::Rax, Self::SYSCALL_BASE_MACOS + 4); // SYS_write
            self.emissor.mov_reg_reg(Reg::R10, Reg::Rdx);
            self.emissor.mov_reg_imm32(Reg::Rdi, 1);
            self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rsi);
        } else {
            self.emissor.mov_reg_imm32(Reg::Rax, 1);
            self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        }
        self.emissor.syscall();
        self.emissor.ret();
    }

    /// `_print_char`: escreve o byte baixo de `rdi` em stdout.
    fn emitir_rotina_print_char(&mut self) {
        self.rotulo_auxiliar("_print_char");
        self.emissor.mov_reg_reg(Reg::Rax, Reg::Rdi);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x10]); // sub rsp, 16
        self.emissor.mov_mem8_reg(Reg::Rsp, 0, Reg::Rax);
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rsp);
        if self.formato == FormatoObjeto::Macho64 {
            self.emissor.mov_reg_imm64(Reg::Rax, Self::SYSCALL_BASE_MACOS + 4); // SYS_write
            self.emissor.mov_reg_reg(Reg::R10, Reg::Rdx);
            self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        } else {
            self.emissor.mov_reg_imm32(Reg::Rax, 1);
            self.emissor.mov_reg_imm32(Reg::Rdi, 1);
            self.emissor.mov_reg_imm32(Reg::Rdx, 1);
        }
        self.emissor.syscall();
        self.emissor.bytes(&[0x48, 0x83, 0xC4, 0x10]); // add rsp, 16
        self.emissor.ret();
    }

    /// `_print_newline`: escreve `\n` em stdout.
    fn emitir_rotina_print_newline(&mut self) {
        self.rotulo_auxiliar("_print_newline");
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x10]); // sub rsp, 16
        self.emissor.mov_mem8_imm(Reg::Rsp, 0, b'\n');
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rsp);
        if self.formato == FormatoObjeto::Macho64 {
            self.emissor.mov_reg_imm64(Reg::Rax, Self::SYSCALL_BASE_MACOS + 4); // SYS_write
            self.emissor.mov_reg_reg(Reg::R10, Reg::Rdx);
            self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        } else {
            self.emissor.mov_reg_imm32(Reg::Rax, 1);
            self.emissor.mov_reg_imm32(Reg::Rdi, 1);
            self.emissor.mov_reg_imm32(Reg::Rdx, 1);
        }
        self.emissor.syscall();
        self.emissor.bytes(&[0x48, 0x83, 0xC4, 0x10]); // add rsp, 16
        self.emissor.ret();
    }

    /// `_print_bool`: imprime "true"/"false" conforme `rdi`.
    fn emitir_rotina_print_bool(&mut self) {
        self.rotulo_auxiliar("_print_bool");
        let rot_falso = self.emissor.rotulo_unico("bool_falso");
        self.emissor.test_reg_reg(Reg::Rdi, Reg::Rdi);
        self.emissor.jcc_alvo(Cond::E, &rot_falso);
        self.emitir_string_ptr(Reg::Rax, "true");
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.jmp_alvo("_print_string");
        self.emissor.rotulo(&rot_falso);
        self.emitir_string_ptr(Reg::Rax, "false");
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.jmp_alvo("_print_string");
    }

    /// `_print_float`: formata o f64 em `xmm0` com 6 casas decimais usando
    /// SSE2 e syscalls (sem libc). Valores especiais viram nan/inf/-inf.
    fn emitir_rotina_print_float(&mut self) {
        self.rotulo_auxiliar("_print_float");
        self.emitir_corpo_print_float();
    }

    /// Corpo compartilhado de `_print_float`: replica a formatação limpa da VM
    /// (`formatar_float` em vm.rs) — arredonda para 10 casas decimais e remove
    /// zeros à direita. Ex.: 0.1+0.2 -> "0.3", 2.0 -> "2", -2.5 -> "-2.5".
    fn emitir_corpo_print_float(&mut self) {
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x30]); // sub rsp, 48
        // Layout: [rbp-8]=|x|, [rbp-16]=parte inteira, [rbp-24]=fração escalada,
        // [rbp-43..-34]=10 dígitos da fração (MSB em rbp-43, LSB em rbp-34).

        // NaN / infinito: expoente todo 1.
        self.emissor.movq_reg_xmm(Reg::Rax, 0);
        self.emissor.mov_reg_reg(Reg::Rcx, Reg::Rax);
        self.emissor.shr_reg_imm8(Reg::Rcx, 52);
        self.emissor.and_reg_imm32(Reg::Rcx, 0x7FF);
        self.emissor.cmp_reg_imm32(Reg::Rcx, 0x7FF);

        let rot_normal = self.emissor.rotulo_unico("flt_normal");
        let rot_nan = self.emissor.rotulo_unico("flt_nan");
        let rot_inf_pos = self.emissor.rotulo_unico("flt_inf_pos");
        let rot_imprimir_str = self.emissor.rotulo_unico("flt_imprimir_str");
        let rot_sem_sinal = self.emissor.rotulo_unico("flt_sem_sinal");
        let rot_sem_carry = self.emissor.rotulo_unico("flt_sem_carry");
        let rot_frac_loop = self.emissor.rotulo_unico("flt_frac_loop");
        let rot_trim = self.emissor.rotulo_unico("flt_trim");
        let rot_trim_fim = self.emissor.rotulo_unico("flt_trim_fim");
        let rot_fim = self.emissor.rotulo_unico("flt_fim");

        self.emissor.jcc_alvo(Cond::Ne, &rot_normal);

        // Valores especiais: NaN, +inf, -inf (mesma grafia da VM/Rust).
        self.emissor.mov_reg_reg(Reg::Rcx, Reg::Rax);
        self.emissor.shl_reg_imm8(Reg::Rcx, 12);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_nan);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ns, &rot_inf_pos);
        self.emitir_string_ptr(Reg::Rax, "-inf");
        self.emissor.jmp_alvo(&rot_imprimir_str);
        self.emissor.rotulo(&rot_inf_pos);
        self.emitir_string_ptr(Reg::Rax, "inf");
        self.emissor.jmp_alvo(&rot_imprimir_str);
        self.emissor.rotulo(&rot_nan);
        self.emitir_string_ptr(Reg::Rax, "NaN");
        self.emissor.rotulo(&rot_imprimir_str);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.call_alvo("_print_string");
        self.emissor.leave();
        self.emissor.ret();

        // Número finito.
        self.emissor.rotulo(&rot_normal);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ns, &rot_sem_sinal);
        self.emissor.mov_reg_imm32(Reg::Rdi, b'-' as u32);
        self.emissor.call_alvo("_print_char");
        self.emissor.mov_reg_imm64(Reg::Rcx, 0x7FFF_FFFF_FFFF_FFFF);
        self.emissor.movq_reg_xmm(Reg::Rax, 0);
        self.emissor.and_reg_reg(Reg::Rax, Reg::Rcx);
        self.emissor.movq_xmm_reg(0, Reg::Rax);
        self.emissor.rotulo(&rot_sem_sinal);
        self.emissor.movsd_mem_xmm(Reg::Rbp, -8, 0);

        // Parte inteira (truncada).
        self.emissor.cvttsd2si(Reg::Rax, 0);
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rax);
        self.emissor.movsd_xmm_mem(0, Reg::Rbp, -8);
        self.emissor.cvtsi2sd(1, Reg::Rax);
        self.emissor.subsd(0, 1);

        // Fração arredondada para 10 casas: floor(frac*1e10 + 0.5).
        self.emissor.mov_reg_imm64(Reg::Rax, 1e10f64.to_bits());
        self.emissor.movq_xmm_reg(1, Reg::Rax);
        self.emissor.mulsd(0, 1);
        self.emissor.mov_reg_imm64(Reg::Rax, 0.5f64.to_bits());
        self.emissor.movq_xmm_reg(1, Reg::Rax);
        self.emissor.addsd(0, 1);
        self.emissor.cvttsd2si(Reg::Rcx, 0);
        // Carry: a fração arredondou para 1.0 -> incrementa a parte inteira.
        self.emissor.mov_reg_imm64(Reg::R11, 10_000_000_000);
        self.emissor.cmp_reg_reg(Reg::Rcx, Reg::R11);
        self.emissor.jcc_alvo(Cond::Ne, &rot_sem_carry);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -16);
        self.emissor.inc_reg(Reg::Rax);
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rax);
        self.emissor.xor_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.rotulo(&rot_sem_carry);
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rcx);

        // Sem fração: imprime apenas a parte inteira (ex.: 2.0 -> "2").
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::E, &rot_fim);

        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -16);
        self.emissor.call_alvo("_print_int");
        self.emissor.mov_reg_imm32(Reg::Rdi, b'.' as u32);
        self.emissor.call_alvo("_print_char");

        // Constrói os 10 dígitos da fração (LSB primeiro, como _print_int).
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -24);
        self.emissor.mov_reg_imm32(Reg::R10, 10);
        self.emissor.lea(Reg::Rsi, Reg::Rbp, -33);
        self.emissor.mov_reg_imm32(Reg::Rcx, 10);
        self.emissor.rotulo(&rot_frac_loop);
        self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.div_reg(Reg::R10);
        self.emissor.add_reg8_imm8(Reg::Rdx, b'0');
        self.emissor.dec_reg(Reg::Rsi);
        self.emissor.mov_mem8_reg(Reg::Rsi, 0, Reg::Rdx);
        self.emissor.dec_reg(Reg::Rcx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_frac_loop);
        // rsi aponta para o dígito mais significativo; rcx foi zerado pelo laço.

        // Remove zeros à direita (mesma regra da VM).
        self.emissor.mov_reg_imm32(Reg::Rcx, 10);
        self.emissor.rotulo(&rot_trim);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::E, &rot_trim_fim);
        self.emissor.dec_reg(Reg::Rcx);
        self.emissor.cmp_mem8_sib_imm8(Reg::Rsi, Reg::Rcx, b'0');
        self.emissor.jcc_alvo(Cond::E, &rot_trim);
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.rotulo(&rot_trim_fim);
        // rcx = dígitos a imprimir, rsi = início do buffer.

        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rcx);
        self.emitir_escrever_stdout();
        self.emissor.leave();
        self.emissor.ret();

        // Caminho sem fração: só a parte inteira.
        self.emissor.rotulo(&rot_fim);
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -16);
        self.emissor.call_alvo("_print_int");
        self.emissor.leave();
        self.emissor.ret();
    }

    /// Escreve `rsi..rdx` em stdout: syscall Linux ou libSystem no macOS.
    fn emitir_escrever_stdout(&mut self) {
        if self.formato == FormatoObjeto::Macho64 {
            self.emissor.mov_reg_imm32(Reg::Rdi, 1); // fd = stdout
            self.emissor.call_alvo("__plt_write");
        } else {
            self.emissor.mov_reg_imm32(Reg::Rax, 1); // SYS_write
            self.emissor.mov_reg_imm32(Reg::Rdi, 1); // fd = stdout
            self.emissor.syscall();
        }
    }


    // --------- Rotinas auxiliares macOS (sintaxe de impressão) ---------

    fn emitir_rotina_print_int_macos(&mut self) {
        self.rotulo_auxiliar("_print_int");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32
        self.emissor.mov_reg_reg(Reg::Rax, Reg::Rdi);
        self.emissor.xor_reg_reg(Reg::R8, Reg::R8);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_pos = self.emissor.rotulo_unico("int_pos");
        self.emissor.jcc_alvo(Cond::Ns, &rot_pos);
        self.emissor.neg_reg(Reg::Rax);
        self.emissor.mov_reg_imm32(Reg::R8, 1);
        self.emissor.rotulo(&rot_pos);

        self.emissor.lea(Reg::Rsi, Reg::Rbp, -1);
        self.emissor.mov_reg_imm32(Reg::R10, 10);
        self.emissor.xor_reg_reg(Reg::Rcx, Reg::Rcx);
        let rot_loop = self.emissor.rotulo_unico("int_loop");
        let rot_sem_sinal = self.emissor.rotulo_unico("int_sem_sinal");
        self.emissor.rotulo(&rot_loop);
        self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.div_reg(Reg::R10);
        self.emissor.add_reg8_imm8(Reg::Rdx, b'0');
        self.emissor.dec_reg(Reg::Rsi);
        self.emissor.mov_mem8_reg(Reg::Rsi, 0, Reg::Rdx);
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ne, &rot_loop);

        self.emissor.test_reg_reg(Reg::R8, Reg::R8);
        self.emissor.jcc_alvo(Cond::E, &rot_sem_sinal);
        self.emissor.dec_reg(Reg::Rsi);
        self.emissor.mov_mem8_imm(Reg::Rsi, 0, b'-');
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.rotulo(&rot_sem_sinal);

        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rcx);
        // write(1, buf, len) do libSystem (stub PLT), em vez de syscall direta
        // (o sandbox do macOS mata syscall direta fora de binário assinado).
        self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        self.emissor.call_alvo("__plt_write");
        self.emissor.leave();
        self.emissor.ret();
    }

    fn emitir_rotina_print_string_macos(&mut self) {
        self.rotulo_auxiliar("_print_string");
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rdi);
        self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
        let rot_loop = self.emissor.rotulo_unico("str_loop");
        let rot_fim = self.emissor.rotulo_unico("str_fim");
        self.emissor.rotulo(&rot_loop);
        self.emissor.cmp_mem8_sib_imm8(Reg::Rsi, Reg::Rdx, 0);
        self.emissor.jcc_alvo(Cond::E, &rot_fim);
        self.emissor.inc_reg(Reg::Rdx);
        self.emissor.jmp_alvo(&rot_loop);
        self.emissor.rotulo(&rot_fim);
        // write(1, buf, len) do libSystem (stub PLT).
        self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        self.emissor.call_alvo("__plt_write");
        self.emissor.ret();
    }

    fn emitir_rotina_print_char_macos(&mut self) {
        self.rotulo_auxiliar("_print_char");
        self.emissor.mov_reg_reg(Reg::Rax, Reg::Rdi);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x10]); // sub rsp, 16
        self.emissor.mov_mem8_reg(Reg::Rsp, 0, Reg::Rax);
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rsp);
        // write(1, buf, 1) do libSystem (stub PLT).
        self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        self.emissor.mov_reg_imm32(Reg::Rdx, 1);
        self.emissor.call_alvo("__plt_write");
        self.emissor.bytes(&[0x48, 0x83, 0xC4, 0x10]); // add rsp, 16
        self.emissor.ret();
    }

    fn emitir_rotina_print_newline_macos(&mut self) {
        self.rotulo_auxiliar("_print_newline");
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x10]); // sub rsp, 16
        self.emissor.mov_mem8_imm(Reg::Rsp, 0, b'\n');
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rsp);
        // write(1, "\n", 1) do libSystem (stub PLT).
        self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        self.emissor.mov_reg_imm32(Reg::Rdx, 1);
        self.emissor.call_alvo("__plt_write");
        self.emissor.bytes(&[0x48, 0x83, 0xC4, 0x10]); // add rsp, 16
        self.emissor.ret();
    }

    fn emitir_rotina_print_bool_macos(&mut self) {
        self.rotulo_auxiliar("_print_bool");
        let rot_falso = self.emissor.rotulo_unico("bool_falso");
        self.emissor.test_reg_reg(Reg::Rdi, Reg::Rdi);
        self.emissor.jcc_alvo(Cond::E, &rot_falso);
        self.emitir_string_ptr(Reg::Rax, "true");
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.jmp_alvo("_print_string");
        self.emissor.rotulo(&rot_falso);
        self.emitir_string_ptr(Reg::Rax, "false");
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.jmp_alvo("_print_string");
    }

    fn emitir_rotina_print_float_macos(&mut self) {
        self.rotulo_auxiliar("_print_float");
        self.emitir_corpo_print_float();
    }


    fn emitir_wrapper_syscall(&mut self, nome: &str, numero: u32) {
        self.rotulo_auxiliar(nome);
        self.emissor.mov_reg_imm32(Reg::Rax, numero);
        self.emissor.syscall();
        self.emissor.ret();
    }

    /// `_fib_abort(rdi = msg)`: erro não capturado — escreve a mensagem no
    /// `_fib_error(rdi = msg)`: propaga um erro não capturado no frame atual
    /// pelos frames chamadores (unwinding entre frames — captura de erros
    /// entre frames, como na VM desde a v0.20.0). Percorre a cadeia de `rbp`
    /// consultando o registro global `__registro_tries` (entradas de 32
    /// bytes: `{inicio, fim, handler, msg_off}`, endereços absolutos via
    /// fixups CodeImm): o primeiro bloco `try` cujo intervalo de código
    /// contenha o PC corrente (no frame atual) ou o endereço de retorno do
    /// chamador (ao propagar) recebe a mensagem no slot `msg_off` e salta
    /// para o handler. A cadeia encerra em `rbp == 0` (main/`_start` no
    /// Linux via `xor ebp`, main no macOS via LC_MAIN, e a fronteira de
    /// corrotinas via `xor rbp` no trampolim) — sem handler na cadeia, cai
    /// em `_fib_abort` (mensagem no stderr + exit 1).
    ///
    /// Registradores usados: rcx/r8/r9/r10/r11/rax/rdx (scratch — todos
    /// caller-saved); rdi (mensagem) é preservado até o handler/abort; rbp
    /// anda pela cadeia.
    fn emitir_rotina_fib_error(&mut self) {
        self.rotulo_auxiliar("_fib_error");
        // rcx = [rsp] = endereço de retorno da chamada a _fib_error (o PC do
        // erro). rsp passa a valer o rsp do momento da falha (remove o
        // retorno da chamada a _fib_error) — correto para handler no frame
        // atual; ao propagar, rsp é recalculado a partir de rbp.
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rsp, 0);
        self.emissor.add_reg_imm32(Reg::Rsp, 8);

        let rot_procurar = self.emissor.rotulo_unico("err_procurar");
        let rot_scan = self.emissor.rotulo_unico("err_scan");
        let rot_next = self.emissor.rotulo_unico("err_next");
        let rot_propagar = self.emissor.rotulo_unico("err_propagar");
        let rot_abort = self.emissor.rotulo_unico("err_abort");
        // v0.24.0: caminho de erro de isolate (só emitido com spawn).
        let rot_iso_err = self.emissor.rotulo_unico("err_iso");

        self.emissor.rotulo(&rot_procurar);
        // r8 = VA do registro; r9 = offset em bytes; r10 = tamanho total.
        self.emitir_endereco_rotulo(Reg::R8, "__registro_tries");
        self.emissor.xor_reg_reg(Reg::R9, Reg::R9);
        self.emissor.mov_reg_imm64(Reg::R10, (self.registro_tries.len() * 32) as u64);

        self.emissor.rotulo(&rot_scan);
        self.emissor.cmp_reg_reg(Reg::R9, Reg::R10);
        self.emissor.jcc_alvo(Cond::Ae, &rot_propagar); // offset >= tamanho
        // r11 = entrada corrente.
        self.emissor.mov_reg_reg(Reg::R11, Reg::R8);
        self.emissor.add_reg_reg(Reg::R11, Reg::R9);
        // pc < inicio → próxima entrada.
        self.emissor.mov_reg_mem(Reg::Rax, Reg::R11, 0);
        self.emissor.cmp_reg_reg(Reg::Rcx, Reg::Rax);
        self.emissor.jcc_alvo(Cond::B, &rot_next);
        // pc >= fim → próxima entrada.
        self.emissor.mov_reg_mem(Reg::Rax, Reg::R11, 8);
        self.emissor.cmp_reg_reg(Reg::Rcx, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ae, &rot_next);
        // Handler encontrado: mensagem no slot do handler + salto.
        self.emissor.mov_reg_mem(Reg::Rax, Reg::R11, 24); // msg_off
        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rbp);
        self.emissor.add_reg_reg(Reg::Rdx, Reg::Rax); // rdx = rbp + msg_off
        self.emissor.mov_mem_reg(Reg::Rdx, 0, Reg::Rdi); // [rdx] = msg
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::R11, 16); // handler_va
        self.emissor.jmp_reg(Reg::Rdx);

        self.emissor.rotulo(&rot_next);
        self.emissor.add_reg_imm32(Reg::R9, 32);
        self.emissor.jmp_alvo(&rot_scan);

        self.emissor.rotulo(&rot_propagar);
        // rax = [rbp] = rbp do chamador; 0 encerra a cadeia (main/`_start`/
        // fronteira de corrotina) → erro não capturado.
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, 0);
        // v0.24.0: MAGIC do quadro de entrada de isolate → o erro pertence a
        // um isolate: registra no contexto (status 2 + "isolate: <msg>") e
        // encerra a thread; o join recupera no site do join.
        if self.usou_spawn {
            self.emissor.mov_reg_imm64(Reg::Rcx, MAGIC_ISO);
            self.emissor.cmp_reg_reg(Reg::Rax, Reg::Rcx);
            self.emissor.jcc_alvo(Cond::E, &rot_iso_err);
        }
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::E, &rot_abort);
        // rcx = [rbp+8] = endereço de retorno no chamador (ponto de captura).
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, 8);
        // rsp = rbp+16: o rsp do chamador no momento da chamada.
        self.emissor.lea(Reg::Rsp, Reg::Rbp, 16);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rax);
        self.emissor.jmp_alvo(&rot_procurar);

        self.emissor.rotulo(&rot_abort);
        // rdi ainda é a mensagem: cauda em _fib_abort.
        self.emissor.jmp_alvo("_fib_abort");

        // Erro dentro de isolate (v0.24.0): rdi = msg; rbp = quadro de
        // entrada; ctx = [rbp-8]. Formata "isolate: <msg>" no heap, grava no
        // contexto (status 2) e encerra a thread (pthread_exit no Mach-O;
        // exit no ELF). O join lê o contexto no site do join.
        if self.usou_spawn {
            self.emissor.rotulo(&rot_iso_err);
            self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32
            // Slots: [rsp] = msg, [rsp+8] = ctx, [rsp+16] = len.
            self.emissor.mov_mem_reg(Reg::Rsp, 0, Reg::Rdi);
            self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, -8); // ctx
            self.emissor.mov_mem_reg(Reg::Rsp, 8, Reg::Rdx);
            // strlen(msg) → r8.
            self.emissor.xor_reg_reg(Reg::R8, Reg::R8);
            let rot_iso_len = self.emissor.rotulo_unico("err_iso_len");
            let rot_iso_len_fim = self.emissor.rotulo_unico("err_iso_len_fim");
            self.emissor.rotulo(&rot_iso_len);
            self.emissor.cmp_mem8_sib_imm8(Reg::Rdi, Reg::R8, 0);
            self.emissor.jcc_alvo(Cond::E, &rot_iso_len_fim);
            self.emissor.inc_reg(Reg::R8);
            self.emissor.jmp_alvo(&rot_iso_len);
            self.emissor.rotulo(&rot_iso_len_fim);
            self.emissor.mov_mem_reg(Reg::Rsp, 16, Reg::R8);
            // buf = _fib_alloc(len + 40) ("isolate:" + " " + msg + NUL).
            self.emissor.mov_reg_reg(Reg::Rdi, Reg::R8);
            self.emissor.add_reg_imm32(Reg::Rdi, 40);
            self.emissor.call_alvo("_fib_alloc"); // rax = buf
            // "isolate:" → [buf]; " " → [buf+8] (qword: espaço + 7 zeros).
            self.emissor.mov_reg_imm64(Reg::Rdx, 0x3A65_7461_6C6F_7369);
            self.emissor.mov_mem_reg(Reg::Rax, 0, Reg::Rdx);
            self.emissor.mov_mem_imm32(Reg::Rax, 8, 0x20);
            // Copia a msg: rep movsb (rdi = buf+9, rsi = msg, rcx = len).
            self.emissor.lea(Reg::Rdi, Reg::Rax, 9);
            self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rsp, 0);
            self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rsp, 16);
            self.emissor.bytes(&[0xF3, 0xA4]); // rep movsb
            // Termina com NUL (rdi avançou até buf+9+len pelo rep movsb).
            self.emissor.mov_mem_imm32(Reg::Rdi, 0, 0);
            // ctx->erro_msg = buf; ctx->status = 2.
            self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rsp, 8); // ctx
            self.emissor.mov_mem_reg(Reg::Rdx, 48, Reg::Rax);
            self.emissor.mov_mem_imm32(Reg::Rdx, 32, 2);
            // Encerra a thread do isolate (não retorna).
            if self.formato == FormatoObjeto::Macho64 {
                self.garantir_externo("pthread_exit");
                self.emissor.xor_reg_reg(Reg::Rdi, Reg::Rdi);
                self.emissor.call_alvo("__plt_pthread_exit");
            } else {
                self.emissor.mov_reg_imm32(Reg::Rax, 60); // SYS_exit
                self.emissor.mov_reg_imm32(Reg::Rdi, 60);
                self.emissor.syscall();
                self.emissor.bytes(&[0x0F, 0x0B]); // ud2 (exit não retorna)
            }
        }
    }

    /// Emite o registro global de blocos `try` (`__registro_tries`) no fim do
    /// código: 32 bytes por entrada — `inicio`, `fim` e `handler` são
    /// endereços absolutos de código (fixups CodeImm) e `msg_off` é o
    /// deslocamento (relativo a `rbp`) do slot da mensagem.
    fn emitir_registro_tries(&mut self) {
        self.rotulo_auxiliar("__registro_tries");
        for r in &self.registro_tries {
            let pos = self.emissor.len();
            self.emissor.u64_le(0);
            self.emissor.fixups.push(Fixup::CodeImm { pos, alvo: r.inicio.clone() });
            let pos = self.emissor.len();
            self.emissor.u64_le(0);
            self.emissor.fixups.push(Fixup::CodeImm { pos, alvo: r.fim.clone() });
            let pos = self.emissor.len();
            self.emissor.u64_le(0);
            self.emissor.fixups.push(Fixup::CodeImm { pos, alvo: r.handler.clone() });
            self.emissor.u64_le(r.msg_off as u64);
        }
    }

    /// stderr (fd 2) e encerra com código 1, como a VM faz ao propagar um erro
    /// sem handler.
    fn emitir_rotina_fib_abort(&mut self) {
        self.rotulo_auxiliar("_fib_abort");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rdi); // salva msg

        // strlen(msg) em rcx.
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, -8);
        self.emissor.xor_reg_reg(Reg::Rcx, Reg::Rcx);
        let rot_len = self.emissor.rotulo_unico("abort_len");
        let rot_len_fim = self.emissor.rotulo_unico("abort_len_fim");
        self.emissor.rotulo(&rot_len);
        self.emissor.cmp_mem8_sib_imm8(Reg::Rsi, Reg::Rcx, 0);
        self.emissor.jcc_alvo(Cond::E, &rot_len_fim);
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.jmp_alvo(&rot_len);
        self.emissor.rotulo(&rot_len_fim);
        // rdx = len (comprimento da mensagem) — usado pelos dois caminhos.
        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rcx);

        if self.formato == FormatoObjeto::Macho64 {
            // write(2, msg, len) e exit(1) via libSystem.
            self.emissor.mov_reg_imm32(Reg::Rdi, 2); // fd = stderr
            self.emissor.call_alvo("__plt_write");
            self.emissor.mov_reg_imm32(Reg::Rdi, 1);
            self.emissor.call_alvo("__plt_exit");
        } else {
            self.emissor.mov_reg_imm32(Reg::Rax, 1); // SYS_write
            self.emissor.mov_reg_imm32(Reg::Rdi, 2); // fd = stderr
            self.emissor.syscall();
            self.emissor.mov_reg_imm32(Reg::Rax, 60); // SYS_exit
            self.emissor.mov_reg_imm32(Reg::Rdi, 1);
            self.emissor.syscall();
        }
        self.emissor.leave();
        self.emissor.ret();
    }

    // --------- Runtime de corotinas (async/await e canais) ---------

    /// `_fib_trocar_contexto(rdi = de, rsi = para)`: salva os registradores
    /// callee-saved + rsp + rip no contexto `de` e restaura os de `para`.
    fn emitir_rotina_trocar_contexto(&mut self) {
        self.rotulo_auxiliar("_fib_trocar_contexto");
        // Salva o contexto atual.
        self.emissor.mov_mem_reg(Reg::Rdi, 0, Reg::Rbx);
        self.emissor.mov_mem_reg(Reg::Rdi, 8, Reg::Rbp);
        self.emissor.mov_mem_reg(Reg::Rdi, 16, Reg::R12);
        self.emissor.mov_mem_reg(Reg::Rdi, 24, Reg::R13);
        self.emissor.mov_mem_reg(Reg::Rdi, 32, Reg::R14);
        self.emissor.mov_mem_reg(Reg::Rdi, 40, Reg::R15);
        self.emissor.mov_mem_reg(Reg::Rdi, 48, Reg::Rsp);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rsp, 0); // endereço de retorno
        self.emissor.mov_mem_reg(Reg::Rdi, 56, Reg::Rax);
        // Restaura o contexto alvo.
        self.emissor.mov_reg_mem(Reg::Rbx, Reg::Rsi, 0);
        self.emissor.mov_reg_mem(Reg::Rbp, Reg::Rsi, 8);
        self.emissor.mov_reg_mem(Reg::R12, Reg::Rsi, 16);
        self.emissor.mov_reg_mem(Reg::R13, Reg::Rsi, 24);
        self.emissor.mov_reg_mem(Reg::R14, Reg::Rsi, 32);
        self.emissor.mov_reg_mem(Reg::R15, Reg::Rsi, 40);
        self.emissor.mov_reg_mem(Reg::Rsp, Reg::Rsi, 48);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rsi, 56);
        self.emissor.jmp_reg(Reg::Rax);
    }

    /// `_fib_enfileirar(rdi = coro)`: adiciona a corotina à fila de prontas.
    /// v0.30.0: corrotinas de nível MAIN vão ao POOL global (anel com
    /// spinlock — workers desenfileiram de qualquer thread); isolates vão à
    /// fila local do bloco (sem lock — corrotinas do isolate só rodam na
    /// thread do isolate). O ramo é r15 == base do main.
    fn emitir_rotina_enfileirar(&mut self) {
        self.rotulo_auxiliar("_fib_enfileirar");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emitir_global(Reg::R11, 0); // r11 = base do main (absoluto)
        self.emissor.cmp_reg_reg(Reg::R15, Reg::R11);
        let rot_pool = self.emissor.rotulo_unico("enf_pool");
        let rot_fim = self.emissor.rotulo_unico("enf_fim");
        // r15 == base do main → POOL global; isolate (!= base) → fila local.
        self.emissor.jcc_alvo(Cond::E, &rot_pool);
        // ----- Fila local (isolate) -----
        // idx = (fila_ini + fila_tam) % 256
        self.emitir_sched(Reg::Rax, Self::G_FILA_INI);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emitir_sched(Reg::Rcx, Self::G_FILA_TAM);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.add_reg_reg(Reg::Rax, Reg::Rcx);
        self.emissor.and_reg_imm32(Reg::Rax, 255);
        // fila[idx] = coro
        self.emissor.mov_reg_reg(Reg::Rcx, Reg::Rax);
        self.emissor.shl_reg_imm8(Reg::Rcx, 3);
        self.emitir_sched(Reg::Rdx, Self::G_FILA);
        self.emissor.add_reg_reg(Reg::Rcx, Reg::Rdx);
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rdi);
        // fila_tam++
        self.emitir_sched(Reg::Rax, Self::G_FILA_TAM);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rax, 0);
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.mov_mem_reg(Reg::Rax, 0, Reg::Rcx);
        self.emissor.jmp_alvo(&rot_fim);
        // ----- Pool global (main) — sob P_LOCK -----
        self.emissor.rotulo(&rot_pool);
        self.emitir_lock_pool(Self::P_LOCK);
        // Cheio: pausa girando (consumidores esvaziam — antes disso o heap
        // esgota: 4096 pilhas de 256 KiB muito antes caberiam em 64 MiB).
        let rot_cheio = self.emissor.rotulo_unico("enf_cheio");
        let rot_ins = self.emissor.rotulo_unico("enf_ins");
        self.emitir_pool_global(Reg::Rcx, Self::P_TAM);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.cmp_reg_imm32(Reg::Rcx, Self::POOL_RING as i32);
        self.emissor.jcc_alvo(Cond::Ge, &rot_cheio);
        self.emissor.jmp_alvo(&rot_ins);
        self.emissor.rotulo(&rot_cheio);
        self.emissor.pause();
        self.emissor.jmp_alvo(&rot_cheio);
        self.emissor.rotulo(&rot_ins);
        // idx = (P_INI + P_TAM) & (POOL_RING-1)
        self.emitir_pool_global(Reg::Rax, Self::P_INI);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emitir_pool_global(Reg::Rcx, Self::P_TAM);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.add_reg_reg(Reg::Rax, Reg::Rcx);
        self.emissor.and_reg_imm32(Reg::Rax, (Self::POOL_RING - 1) as i32);
        // slots[idx] = coro
        self.emitir_pool_global(Reg::Rcx, Self::P_SLOTS);
        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rax);
        self.emissor.shl_reg_imm8(Reg::Rdx, 3);
        self.emissor.add_reg_reg(Reg::Rcx, Reg::Rdx);
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rdi);
        // P_TAM++ (rcx = ENDEREÇO; rdx = valor).
        self.emitir_pool_global(Reg::Rcx, Self::P_TAM);
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rcx, 0);
        self.emissor.inc_reg(Reg::Rdx);
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rdx);
        self.emitir_unlock_pool(Self::P_LOCK);
        self.emissor.rotulo(&rot_fim);
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_fib_pool_dequeue() -> rax`: desenfileira uma corotina do anel
    /// global do pool (sob P_LOCK); 0 se vazio. Usada pelo wait-loop do
    /// main (worker 0) e pelos workers (v0.30.0).
    fn emitir_rotina_pool_dequeue(&mut self) {
        self.rotulo_auxiliar("_fib_pool_dequeue");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emitir_lock_pool(Self::P_LOCK);
        self.emitir_pool_global(Reg::Rcx, Self::P_TAM);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        let rot_vazia = self.emissor.rotulo_unico("pd_vazia");
        let rot_fim = self.emissor.rotulo_unico("pd_fim");
        self.emissor.jcc_alvo(Cond::E, &rot_vazia);
        // rax = slots[P_INI & (RING-1)]
        self.emitir_pool_global(Reg::Rdx, Self::P_INI);
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rdx, 0);
        self.emissor.and_reg_imm32(Reg::Rdx, (Self::POOL_RING - 1) as i32);
        self.emitir_pool_global(Reg::Rax, Self::P_SLOTS);
        self.emissor.mov_reg_reg(Reg::Rcx, Reg::Rdx);
        self.emissor.shl_reg_imm8(Reg::Rcx, 3);
        self.emissor.add_reg_reg(Reg::Rax, Reg::Rcx);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        // P_INI = (P_INI + 1) & (RING-1); P_TAM--
        self.emissor.inc_reg(Reg::Rdx);
        self.emissor.and_reg_imm32(Reg::Rdx, (Self::POOL_RING - 1) as i32);
        self.emitir_pool_global(Reg::Rcx, Self::P_INI);
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rdx);
        // P_TAM-- (rcx = ENDEREÇO; rdx = valor — antes o store escrevia em
        // [valor], escritura selvagem).
        self.emitir_pool_global(Reg::Rcx, Self::P_TAM);
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rcx, 0);
        self.emissor.dec_reg(Reg::Rdx);
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rdx);
        self.emitir_unlock_pool(Self::P_LOCK);
        self.emissor.jmp_alvo(&rot_fim);
        self.emissor.rotulo(&rot_vazia);
        self.emitir_unlock_pool(Self::P_LOCK);
        self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.rotulo(&rot_fim);
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_fib_wait_loop` (v0.30.0): roda no ctx do agendador do MAIN — o main
    /// thread é o worker 0 do pool: desenfileira do anel global, executa a
    /// corotina (loop_ctx = este ctx — o trampolim volta aqui) e, com a fila
    /// vazia, dorme 100µs. Com DRAIN pendente e nenhuma corotina viva do
    /// pool, devolve o controle à main (aguardar_todas conclui).
    fn emitir_rotina_wait_loop(&mut self) {
        self.rotulo_auxiliar("_fib_wait_loop");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32 (timespec)
        let rot_loop = self.emissor.rotulo_unico("wl_loop");
        let rot_vazia = self.emissor.rotulo_unico("wl_vazia");
        let rot_sono = self.emissor.rotulo_unico("wl_sono");
        self.emissor.rotulo(&rot_loop);
        // v0.30.0 Etapa 2: WAKE tem prioridade — o wake do main_coro (futuro
        // concluído / rendezvous de canal gravado por qualquer worker) só
        // pode retomar AQUI: o contexto da main não pode correr num worker
        // (o exit dela é do processo). lock xchg consome de forma atômica.
        self.emitir_pool_global(Reg::R11, Self::WAKE);
        // lock xchg com 0 consome de forma atômica (o slot volta a 0 — com o
        // idiom do spinlock (xchg com 1) o slot ficaria ENVENENADO com 1 e a
        // próxima iteração trataria 1 como ponteiro de quadro → SEGV).
        self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.lock_xchg_mem64(Reg::R11, 0);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_sem_wake = self.emissor.rotulo_unico("wl_sem_wake");
        self.emissor.jcc_alvo(Cond::E, &rot_sem_wake); // nada a acordar
        // loop_ctx = este ctx AGEND; retoma o main_coro.
        self.emissor.lea(Reg::Rcx, Reg::R15, Self::G_CTX_AGEND as i32);
        self.emissor.mov_mem_reg(Reg::Rax, Self::LOOP_CTX_OFF as i32, Reg::Rcx);
        self.emissor.lea(Reg::Rdi, Reg::R15, Self::G_CTX_AGEND as i32);
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rax);
        self.emissor.call_alvo("_fib_trocar_contexto");
        self.emissor.add_reg_imm32(Reg::Rsp, 8); // desce o slot do ret
        self.emissor.jmp_alvo(&rot_loop);
        self.emissor.rotulo(&rot_sem_wake);
        self.emissor.call_alvo("_fib_pool_dequeue");
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::E, &rot_vazia);
        // loop_ctx = este ctx AGEND: corotina concluída/suspensa volta aqui.
        self.emissor.lea(Reg::Rcx, Reg::R15, Self::G_CTX_AGEND as i32);
        self.emissor.mov_mem_reg(Reg::Rax, Self::LOOP_CTX_OFF as i32, Reg::Rcx);
        self.emissor.lea(Reg::Rdi, Reg::R15, Self::G_CTX_AGEND as i32);
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rax);
        self.emissor.call_alvo("_fib_trocar_contexto");
        // Retomado (corotina concluiu/suspendeu): desenha a próxima. O
        // `add rsp, 8` desce o slot do endereço de retorno (sem ele o anel
        // do ctx vaza 8 bytes por iteração — bug latente do laço antigo).
        self.emissor.add_reg_imm32(Reg::Rsp, 8);
        self.emissor.jmp_alvo(&rot_loop);
        // Fila vazia: drain concluído?
        self.emissor.rotulo(&rot_vazia);
        self.emitir_pool_global(Reg::Rax, Self::DRAIN);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::E, &rot_sono);
        self.emitir_pool_global(Reg::Rcx, Self::P_VIVAS);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_sono); // tarefas em workers
        // Drain concluído: limpa a flag e volta para a main.
        self.emitir_pool_global(Reg::Rax, Self::DRAIN);
        self.emissor.mov_mem_imm32(Reg::Rax, 0, 0);
        self.emitir_sched(Reg::Rdi, Self::G_CTX_AGEND);
        self.emitir_sched(Reg::Rax, Self::G_CORO_PRINC);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rax);
        self.emissor.call_alvo("_fib_trocar_contexto");
        // Dorme 100µs e recheca (fila vazia, sem drain — main suspensa
        // aguardando um futuro que workers concluem).
        self.emissor.rotulo(&rot_sono);
        self.emissor.mov_reg_imm32(Reg::Rax, 0);
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rax);
        self.emissor.mov_reg_imm32(Reg::Rax, 100000);
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rax);
        self.emissor.lea(Reg::Rdi, Reg::Rbp, -8);
        self.emissor.xor_reg_reg(Reg::Rsi, Reg::Rsi);
        if self.formato == FormatoObjeto::Macho64 {
            self.garantir_externo("nanosleep");
            self.emissor.call_alvo("__plt_nanosleep");
        } else {
            self.emissor.mov_reg_imm32(Reg::Rax, 35);
            self.emissor.syscall();
        }
        self.emissor.jmp_alvo(&rot_loop);
    }

    /// `_fib_worker_thread` (v0.30.0 Etapa 2): worker do pool — roda na
    /// pilha própria (clone/pthread), desenfileira corotinas do anel global
    /// e as executa (loop_ctx = slot de 64B na pilha do próprio worker — o
    /// trampolim devolve o controle aqui quando a corotina conclui/suspende;
    /// rbp é callee-saved, então o slot sobrevive às trocas). Idle: checa
    /// SHUTDOWN e dorme 100µs. ELF: encerra com SYS_exit(0) — só esta
    /// thread (CLONE_THREAD); Mach-O: retorna (pthread_exit implícito).
    fn emitir_rotina_worker_thread(&mut self) {
        self.rotulo_auxiliar("_fib_worker_thread");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x81, 0xEC, 0x58, 0x00, 0x00, 0x00]); // sub rsp, 88
        // Frame: loop_ctx (Contexto 64B) em rbp-88..rbp-25; timespec em
        // rbp-8 (seg) / rbp-16 (nseg).
        self.emitir_global(Reg::R15, 0); // r15 = base do main (pool é global)
        self.emissor.xor_reg_reg(Reg::R12, Reg::R12); // sentinela: não é corotina
        let rot_loop = self.emissor.rotulo_unico("wt_loop");
        let rot_idle = self.emissor.rotulo_unico("wt_idle");
        let rot_exit = self.emissor.rotulo_unico("wt_exit");
        self.emissor.rotulo(&rot_loop);
        self.emissor.call_alvo("_fib_pool_dequeue");
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::E, &rot_idle);
        // loop_ctx da corotina = este slot; trocar(de = &loop_ctx,
        // para = coro->ctx@0).
        self.emissor.lea(Reg::Rcx, Reg::Rbp, -88);
        self.emissor.mov_mem_reg(Reg::Rax, Self::LOOP_CTX_OFF as i32, Reg::Rcx);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rcx);
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rax);
        self.emissor.call_alvo("_fib_trocar_contexto");
        // Desce o slot do endereço de retorno (vazamento de 8B/iteração).
        self.emissor.add_reg_imm32(Reg::Rsp, 8);
        self.emissor.jmp_alvo(&rot_loop);
        // Idle: pediram shutdown? encerra; senão dorme 100µs e recheca.
        self.emissor.rotulo(&rot_idle);
        self.emitir_pool_global(Reg::Rcx, Self::SHUTDOWN);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_exit);
        self.emissor.mov_reg_imm32(Reg::Rax, 0);
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rax);
        self.emissor.mov_reg_imm32(Reg::Rax, 100000);
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rax);
        self.emissor.lea(Reg::Rdi, Reg::Rbp, -8);
        self.emissor.xor_reg_reg(Reg::Rsi, Reg::Rsi);
        if self.formato == FormatoObjeto::Macho64 {
            self.garantir_externo("nanosleep");
            self.emissor.call_alvo("__plt_nanosleep");
        } else {
            self.emissor.mov_reg_imm32(Reg::Rax, 35); // SYS_nanosleep
            self.emissor.syscall();
        }
        self.emissor.jmp_alvo(&rot_loop);
        self.emissor.rotulo(&rot_exit);
        if self.formato == FormatoObjeto::Macho64 {
            // pthread_create chamou esta função: retorna → pthread_exit(rax).
            self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
            self.emissor.leave();
            self.emissor.ret();
        } else {
            // clone não tem retorno: encerra só esta thread (SYS_exit; o
            // exit_group do _start/sys_exit cuida do processo todo).
            self.emissor.xor_reg_reg(Reg::Rdi, Reg::Rdi);
            self.emissor.mov_reg_imm32(Reg::Rax, 60); // SYS_exit
            self.emissor.syscall();
            self.emissor.bytes(&[0x0F, 0x0B]); // ud2
        }
    }

    /// `_fib_pool_start` (v0.30.0 Etapa 2): cria os workers do pool
    /// (`POOL_WORKERS` threads) na entrada da main — corrotinas
    /// fire-and-forget passam a rodar em paralelo com o corpo da main.
    /// ELF: `clone` com CLONE_THREAD (threads do MESMO grupo — o
    /// exit_group do _start/sys_exit as encerra todas juntas); Mach-O:
    /// `pthread_create`. Pilha de 64 KiB por worker (o próprio worker só
    /// roda o laço; corotinas usam as pilhas de 256 KiB dos quadros).
    /// Programas sem async recebem um stub `ret` (a main chama sempre).
    fn emitir_rotina_pool_start(&mut self) {
        self.rotulo_auxiliar("_fib_pool_start");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32 (3 tids)
        if !self.usou_async {
            self.emissor.leave();
            self.emissor.ret();
            return;
        }
        let rot_err = self.emissor.rotulo_unico("ps_err");
        for i in 0..Self::POOL_WORKERS {
            if self.formato == FormatoObjeto::Elf64 {
                // mmap(0, 64 KiB, RW, PRIVATE|ANONYMOUS, -1, 0) — pilha do
                // worker (syscalls crus só no ELF; o Mach-O usa libSystem).
                self.emissor.xor_reg_reg(Reg::Rdi, Reg::Rdi);
                self.emissor.mov_reg_imm32(Reg::Rsi, 0x10000);
                self.emissor.mov_reg_imm32(Reg::Rdx, 3); // PROT_READ|PROT_WRITE
                self.emissor.mov_reg_imm32(Reg::R10, 0x22); // PRIVATE|ANONYMOUS
                self.emissor.mov_reg_imm64(Reg::R8, u64::MAX); // fd = -1
                self.emissor.xor_reg_reg(Reg::R9, Reg::R9);
                self.emissor.mov_reg_imm32(Reg::Rax, 9); // SYS_mmap
                self.emissor.syscall();
                // rax >= -4096 (sem sinal) → falha.
                self.emissor.mov_reg_imm64(Reg::Rcx, u64::MAX - 4095);
                self.emissor.cmp_reg_reg(Reg::Rax, Reg::Rcx);
                self.emissor.jcc_alvo(Cond::Ae, &rot_err);
                // clone(flags, top-16, ptid, tls, ctid) — 0x14F00 =
                // CLONE_THREAD|VM|FS|FILES|SIGHAND|SYSVSEM: o filho é uma
                // THREAD do mesmo grupo (exit_group as encerra; ninguém
                // as espera — sem wait4/ctid).
                self.emissor.add_reg_imm32(Reg::Rax, 0x10000 - 16);
                self.emissor.mov_reg_imm32(Reg::Rdi, 0x14F00);
                self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rax); // pilha = top-16
                self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx); // ptid = NULL
                self.emissor.xor_reg_reg(Reg::R10, Reg::R10); // tls = 0
                self.emissor.xor_reg_reg(Reg::R8, Reg::R8); // ctid = NULL
                self.emissor.mov_reg_imm32(Reg::Rax, 56); // SYS_clone
                self.emissor.syscall();
                // Filho (rax = 0): entra no laço do worker na pilha nova.
                self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
                self.emissor.jcc_alvo(Cond::E, "_fib_worker_thread");
                // Pai: rax < 0 → falha.
                self.emissor.jcc_alvo(Cond::S, &rot_err);
            } else {
                // pthread_create(&tid_i, NULL, _fib_worker_thread, NULL) —
                // a libSystem aloca a pilha do worker.
                self.garantir_externo("pthread_create");
                self.emissor.lea(Reg::Rdi, Reg::Rbp, -((8 + i * 8) as i32));
                self.emissor.xor_reg_reg(Reg::Rsi, Reg::Rsi); // attr = NULL
                self.emitir_endereco_rotulo(Reg::Rdx, "_fib_worker_thread");
                self.emissor.xor_reg_reg(Reg::Rcx, Reg::Rcx); // arg = NULL
                self.emissor.call_alvo("__plt_pthread_create");
                self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
                self.emissor.jcc_alvo(Cond::Ne, &rot_err);
            }
        }
        self.emissor.leave();
        self.emissor.ret();
        self.emissor.rotulo(&rot_err);
        self.emitir_string_ptr(Reg::Rdi, "fib: falha ao criar worker do pool\n");
        self.precisa_abort = true;
        self.emissor.call_alvo("_fib_abort");
    }

    /// `_fib_inicializar_agendador()`: cria o coro da main, a pilha do
    /// agendador e o contexto dele (uma única vez).
    fn emitir_rotina_inicializar_agendador(&mut self) {
        self.rotulo_auxiliar("_fib_inicializar_agendador");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32 (slots -8/-16)
        // Já inicializado?
        let rot_fim = self.emissor.rotulo_unico("ag_inic_fim");
        self.emitir_sched(Reg::Rax, Self::G_INICIALIZADO);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ne, &rot_fim);
        // Marca inicializado.
        self.emitir_sched(Reg::Rcx, Self::G_INICIALIZADO);
        self.emissor.mov_reg_imm64(Reg::Rdx, 1);
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rdx);
        // Pilha do agendador: malloc(65536).
        self.emissor.mov_reg_imm32(Reg::Rdi, 65536);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_alloc");
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rax);
        // coro da main: calloc(1, 224) (v0.30.0: loop_ctx@216).
        self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        self.emissor.mov_reg_imm32(Reg::Rsi, Self::CORO_FRAME_TAM as u32);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_calloc");
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rax);
        // coro_principal = coro; coro_atual = coro.
        self.emitir_sched(Reg::Rcx, Self::G_CORO_PRINC);
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rax);
        self.emitir_sched(Reg::Rcx, Self::G_CORO_ATUAL);
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rax);
        // Contexto do agendador: rsp = pilha + 65536; rip = _fib_wait_loop
        // (base do main — v0.30.0: pool global) ou _fib_loop_agendador
        // (blocos de isolate — fila local).
        self.emitir_sched(Reg::Rcx, Self::G_CTX_AGEND);
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, -8);
        self.emissor.add_reg_imm32(Reg::Rdx, 65536);
        self.emissor.mov_mem_reg(Reg::Rcx, 48, Reg::Rdx); // rsp
        {
            let pos = self.emissor.mov_reg_imm64_placeholder(Reg::Rax);
            self.emissor
                .fixups
                .push(Fixup::CodeImm { pos, alvo: "_fib_loop_agendador".to_string() });
        }
        {
            let pos = self.emissor.mov_reg_imm64_placeholder(Reg::Rdx);
            self.emissor
                .fixups
                .push(Fixup::CodeImm { pos, alvo: "_fib_wait_loop".to_string() });
        }
        self.emitir_global(Reg::R11, 0); // r11 = base do main (absoluto)
        self.emissor.cmp_reg_reg(Reg::R15, Reg::R11);
        let rot_rip_local = self.emissor.rotulo_unico("ag_inic_rip_local");
        let rot_rip_fim = self.emissor.rotulo_unico("ag_inic_rip_fim");
        self.emissor.jcc_alvo(Cond::Ne, &rot_rip_local); // isolate → local
        self.emissor.mov_mem_reg(Reg::Rcx, 56, Reg::Rdx); // rip = wait_loop
        self.emissor.jmp_alvo(&rot_rip_fim);
        self.emissor.rotulo(&rot_rip_local);
        self.emissor.mov_mem_reg(Reg::Rcx, 56, Reg::Rax); // rip = loop_agendador
        self.emissor.rotulo(&rot_rip_fim);
        // r15 = base corrente: o laço do agendador roda neste contexto e
        // precisa acessar o PRÓPRIO estado (o ctx do BSS começa zerado).
        self.emissor.mov_mem_reg(Reg::Rcx, 40, Reg::R15);
        self.emissor.rotulo(&rot_fim);
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_fib_loop_agendador`: roda no contexto do agendador; desenfileira e
    /// executa corotinas até a fila esvaziar e todas concluírem.
    fn emitir_rotina_loop_agendador(&mut self) {
        self.rotulo_auxiliar("_fib_loop_agendador");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        let rot_loop = self.emissor.rotulo_unico("ag_loop");
        let rot_vazia = self.emissor.rotulo_unico("ag_vazia");
        let rot_concluidas = self.emissor.rotulo_unico("ag_concluidas");
        self.emissor.rotulo(&rot_loop);
        // fila vazia?
        self.emitir_sched(Reg::Rax, Self::G_FILA_TAM);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::E, &rot_vazia);
        // dequeue: coro = fila[ini]; ini = (ini+1)%256; tam--
        self.emitir_sched(Reg::Rcx, Self::G_FILA_INI);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emitir_sched(Reg::Rdx, Self::G_FILA);
        self.emissor.mov_reg_reg(Reg::R8, Reg::Rcx);
        self.emissor.shl_reg_imm8(Reg::R8, 3);
        self.emissor.add_reg_reg(Reg::R8, Reg::Rdx);
        self.emissor.mov_reg_mem(Reg::R8, Reg::R8, 0); // r8 = coro
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.and_reg_imm32(Reg::Rcx, 255);
        self.emitir_sched(Reg::Rdx, Self::G_FILA_INI);
        self.emissor.mov_mem_reg(Reg::Rdx, 0, Reg::Rcx);
        self.emitir_sched(Reg::Rdx, Self::G_FILA_TAM);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rdx, 0);
        self.emissor.dec_reg(Reg::Rcx);
        self.emitir_sched(Reg::Rdx, Self::G_FILA_TAM);
        self.emissor.mov_mem_reg(Reg::Rdx, 0, Reg::Rcx);
        // coro_atual = coro
        self.emitir_sched(Reg::Rcx, Self::G_CORO_ATUAL);
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::R8);
        // v0.30.0: loop_ctx do isolate = este ctx AGEND — o trampolim
        // devolve o controle aqui quando a corotina concluir/suspender.
        self.emissor.lea(Reg::Rdx, Reg::R15, Self::G_CTX_AGEND as i32);
        self.emissor.mov_mem_reg(Reg::R8, Self::LOOP_CTX_OFF as i32, Reg::Rdx);
        // trocar(&ctx_agend, &coro->ctx) — coro->ctx no offset 0
        self.emissor.lea(Reg::Rdi, Reg::R15, Self::G_CTX_AGEND as i32);
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::R8);
        self.emissor.call_alvo("_fib_trocar_contexto");
        // Desce o slot do endereço de retorno (sem ele o anel do ctx vaza
        // 8 bytes por iteração — bug latente corrigido na v0.30.0).
        self.emissor.add_reg_imm32(Reg::Rsp, 8);
        self.emissor.jmp_alvo(&rot_loop);
        // Fila vazia: se vivas == 0, tudo concluído — volta para a main.
        self.emissor.rotulo(&rot_vazia);
        self.emitir_sched(Reg::Rax, Self::G_VIVAS);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ne, &rot_loop); // deadlock: segue girando
        self.emissor.rotulo(&rot_concluidas);
        self.emitir_sched(Reg::Rdi, Self::G_CTX_AGEND);
        self.emitir_sched(Reg::Rax, Self::G_CORO_PRINC);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rax);
        self.emissor.call_alvo("_fib_trocar_contexto");
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_fib_await(rdi = id do futuro) -> rax = valor (int) / xmm0 = valor (float)`.
    /// Se o futuro não concluiu, suspende a corotina atual até ser acordada.
    fn emitir_rotina_await(&mut self) {
        self.rotulo_auxiliar("_fib_await");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rdi); // id
        // fut = G_FUTUROS + id*32
        self.emissor.mov_reg_reg(Reg::Rax, Reg::Rdi);
        self.emissor.mov_reg_imm64(Reg::Rcx, 32);
        self.emissor.imul_reg_reg(Reg::Rax, Reg::Rcx);
        self.emitir_sched(Reg::Rcx, Self::G_FUTUROS);
        self.emissor.add_reg_reg(Reg::Rax, Reg::Rcx);
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rax); // &fut
        // v0.30.0: aguardador = r12 (corotina em execução) ou, na main
        // (r12 == 0 — sentinela), o coro principal do bloco. done conferido
        // sob F_LOCK (a tabela do main é global): sem lost wakeup com o
        // trampolim (que grava done+aguardador sob o mesmo lock).
        self.emissor.test_reg_reg(Reg::R12, Reg::R12);
        let rot_esp_fim = self.emissor.rotulo_unico("aw_esp_fim");
        let rot_esp_join = self.emissor.rotulo_unico("aw_esp_join");
        self.emissor.jcc_alvo(Cond::Ne, &rot_esp_fim); // corrotina → r12
        self.emitir_sched(Reg::Rcx, Self::G_CORO_PRINC); // main: deref
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.jmp_alvo(&rot_esp_join);
        self.emissor.rotulo(&rot_esp_fim);
        self.emissor.mov_reg_reg(Reg::Rcx, Reg::R12);
        self.emissor.rotulo(&rot_esp_join);
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rcx); // waiter
        self.emitir_lock_pool(Self::F_LOCK);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -16); // fut
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rcx, 16); // done
        self.emissor.test_reg_reg(Reg::Rdx, Reg::Rdx);
        let rot_susp = self.emissor.rotulo_unico("await_susp");
        let rot_pronto = self.emissor.rotulo_unico("await_pronto");
        let rot_done_ja = self.emissor.rotulo_unico("await_done_ja");
        self.emissor.jcc_alvo(Cond::Ne, &rot_done_ja); // concluído → unlock + lê
        // Não concluído: registra o aguardador, solta o lock e suspende.
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, -24); // waiter
        self.emissor.mov_mem_reg(Reg::Rcx, 24, Reg::Rdx); // fut->aguardador
        self.emitir_unlock_pool(Self::F_LOCK);
        // Suspende: de = quadro do aguardador (ctx no offset 0); para =
        // loop_ctx da corotina (r12 != 0) ou o ctx AGEND corrente (main /
        // alvo de isolate — r12 == 0).
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rdx);
        self.emissor.test_reg_reg(Reg::R12, Reg::R12);
        let rot_para_agend = self.emissor.rotulo_unico("aw_para_agend");
        let rot_para_fim = self.emissor.rotulo_unico("aw_para_fim");
        // r12 == 0 (main/alvo de isolate) → ctx AGEND; corrotina → loop_ctx.
        self.emissor.jcc_alvo(Cond::E, &rot_para_agend);
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::R12, Self::LOOP_CTX_OFF as i32);
        self.emissor.jmp_alvo(&rot_para_fim);
        self.emissor.rotulo(&rot_para_agend);
        self.emitir_sched(Reg::Rsi, Self::G_CTX_AGEND);
        self.emissor.rotulo(&rot_para_fim);
        self.emissor.call_alvo("_fib_trocar_contexto");
        // Retomado: futuro concluído (o lock já foi solto antes da suspensão).
        self.emissor.rotulo(&rot_pronto);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -16);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rax, 0); // valor_int
        self.emissor.movsd_xmm_mem(0, Reg::Rax, 8); // valor_float
        self.emissor.mov_reg_reg(Reg::Rax, Reg::Rcx);
        self.emissor.leave();
        self.emissor.ret();
        // v0.30.0: "já concluído" no primeiro check (a corotina rodou num
        // worker e concluiu antes do await): solta o F_LOCK e lê o valor. O
        // resume pós-suspende cai em rot_pronto SEM desbloquear de novo — o
        // lock foi solto antes da suspensão; um segundo unlock soltaria o
        // lock de OUTRO thread (deadlock com spins de todos).
        self.emissor.rotulo(&rot_done_ja);
        self.emitir_unlock_pool(Self::F_LOCK);
        self.emissor.jmp_alvo(&rot_pronto);
    }

    /// `_fib_nova_corotina() -> rax = id do futuro`: os argumentos já estão nos
    /// registradores da ABI e `G_FN_PEND` guarda o endereço da função async.
    /// Aloca coro + pilha, salva os registradores e enfileira.
    fn emitir_rotina_nova_corotina(&mut self) {
        self.rotulo_auxiliar("_fib_nova_corotina");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        // Salva os argumentos (registradores) na pilha antes de qualquer call.
        self.emissor.push(Reg::Rdi);
        self.emissor.push(Reg::Rsi);
        self.emissor.push(Reg::Rdx);
        self.emissor.push(Reg::Rcx);
        self.emissor.push(Reg::R8);
        self.emissor.push(Reg::R9);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x60]); // sub rsp, 96
        for i in 0..8 {
            self.emissor.movsd_mem_xmm(Reg::Rsp, (i * 8) as i32, i as u8);
        }
        // rbp-16..-56: gpr; rbp-144..-88: fpr (rsp = rbp-144).
        self.emissor.call_alvo("_fib_inicializar_agendador");
        // stack = malloc(262144)
        self.emissor.mov_reg_imm32(Reg::Rdi, 262144);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_alloc");
        self.emissor.mov_mem_reg(Reg::Rbp, -72, Reg::Rax);
        // coro = calloc(1, 224) (v0.30.0: loop_ctx@216)
        self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        self.emissor.mov_reg_imm32(Reg::Rsi, Self::CORO_FRAME_TAM as u32);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_calloc");
        self.emissor.mov_mem_reg(Reg::Rbp, -64, Reg::Rax); // coro
        // coro->fn = G_FN_PEND
        self.emitir_sched(Reg::Rcx, Self::G_FN_PEND);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.mov_mem_reg(Reg::Rax, 64, Reg::Rcx);
        // coro->gpr[i] = salvos (push rdi é o primeiro: rbp-8, -16, -24, ...)
        for i in 0..6 {
            self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -8 - (i * 8) as i32);
            self.emissor.mov_mem_reg(Reg::Rax, (72 + i * 8) as i32, Reg::Rcx);
        }
        // coro->fpr[i] = xmm salvos
        for i in 0..8 {
            self.emissor.movsd_xmm_mem(i as u8, Reg::Rbp, -144 + (i * 8) as i32);
            self.emissor.movsd_mem_xmm(Reg::Rax, (120 + i * 8) as i32, i as u8);
        }
        // coro->stack_ptr = stack
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -72);
        self.emissor.mov_mem_reg(Reg::Rax, 184, Reg::Rcx);
        // coro->ctx: rsp = topo da pilha; r12 = próprio coro; rip = trampolim.
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rax, 184); // stack_ptr
        self.emissor.add_reg_imm32(Reg::Rcx, 262144);
        self.emissor.mov_mem_reg(Reg::Rax, 48, Reg::Rcx); // ctx.rsp
        self.emissor.mov_reg_reg(Reg::Rcx, Reg::Rax); // rdx temporário? não: rcx = coro
        self.emissor.mov_mem_reg(Reg::Rax, 16, Reg::Rcx); // ctx.r12 = coro
        // ctx.r15 = base corrente (v0.26.0): a corotina roda com o estado de
        // escalonamento certo — o BSS do main ou o bloco do isolate.
        self.emissor.mov_mem_reg(Reg::Rax, 40, Reg::R15);
        {
            let pos = self.emissor.mov_reg_imm64_placeholder(Reg::Rcx);
            self.emissor
                .fixups
                .push(Fixup::CodeImm { pos, alvo: "_fib_coro_trampolim".to_string() });
        }
        self.emissor.mov_mem_reg(Reg::Rax, 56, Reg::Rcx); // ctx.rip
        // coro->futuro_id = futuros_tam; futuros_tam++
        self.emitir_sched(Reg::Rcx, Self::G_FUTUROS_TAM);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.mov_mem_reg(Reg::Rax, 200, Reg::Rcx);
        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rcx); // id (retorno)
        self.emissor.inc_reg(Reg::Rcx);
        self.emitir_sched(Reg::R8, Self::G_FUTUROS_TAM);
        self.emissor.mov_mem_reg(Reg::R8, 0, Reg::Rcx);
        // v0.29.0: env da closure async (0 nas funções nomeadas) — o
        // trampolim restaura r10 antes da chamada. DEPOIS do id/tam
        // (rcx é reusado — antes, o env sobrescrevia o id de retorno).
        self.emitir_sched(Reg::Rcx, Self::G_FN_ENV);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.mov_mem_reg(Reg::Rax, 208, Reg::Rcx);
        // enfileira a corotina (pool global p/ main, fila local p/ isolate);
        // vivas++ (rdx guarda o id — preservar!). v0.30.0: corrotinas de
        // nível main contam no POOL_VIVAS (atômico — workers leem/decrementam
        // de outras threads).
        self.emissor.push(Reg::Rdx);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.call_alvo("_fib_enfileirar");
        self.emitir_global(Reg::R11, 0);
        self.emissor.cmp_reg_reg(Reg::R15, Reg::R11);
        let rot_vivas_local = self.emissor.rotulo_unico("nc_vivas_local");
        let rot_vivas_fim = self.emissor.rotulo_unico("nc_vivas_fim");
        self.emissor.jcc_alvo(Cond::Ne, &rot_vivas_local); // isolate
        self.emitir_pool_global(Reg::Rax, Self::P_VIVAS);
        self.emissor.lock_incq_mem64(Reg::Rax, 0);
        self.emissor.jmp_alvo(&rot_vivas_fim);
        self.emissor.rotulo(&rot_vivas_local);
        self.emitir_sched(Reg::Rax, Self::G_VIVAS);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rax, 0);
        self.emissor.inc_reg(Reg::Rcx);
        self.emissor.mov_mem_reg(Reg::Rax, 0, Reg::Rcx);
        self.emissor.rotulo(&rot_vivas_fim);
        self.emissor.pop(Reg::Rdx);
        // retorno: rax = id do futuro
        self.emissor.mov_reg_reg(Reg::Rax, Reg::Rdx);
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_fib_coro_trampolim` (r12 = coro): restaura os argumentos, executa a
    /// função async, grava o valor no futuro, acorda o aguardador e devolve o
    /// controle ao agendador (a corotina não volta mais).
    fn emitir_rotina_coro_trampolim(&mut self) {
        self.rotulo_auxiliar("_fib_coro_trampolim");
        // Encerra a cadeia de frames da corrotina: o rbp herdado da troca de
        // contexto não pertence a esta pilha — zerar garante que o
        // unwinding de erros (`_fib_error`) pare na fronteira da corrotina
        // (rbp == 0 → erro não capturado) em vez de caminhar sobre memória
        // estranha.
        self.emissor.xor_reg_reg(Reg::Rbp, Reg::Rbp);
        for i in 0..6 {
            let regs = [Reg::Rdi, Reg::Rsi, Reg::Rdx, Reg::Rcx, Reg::R8, Reg::R9];
            self.emissor.mov_reg_mem(regs[i], Reg::R12, (72 + i * 8) as i32);
        }
        for i in 0..8 {
            self.emissor.movsd_xmm_mem(i as u8, Reg::R12, (120 + i * 8) as i32);
        }
        self.emissor.mov_reg_mem(Reg::Rax, Reg::R12, 64);
        // v0.29.0: env da closure async (funções nomeadas têm 0 — o corpo
        // não lê r10).
        self.emissor.mov_reg_mem(Reg::R10, Reg::R12, 208);
        self.emissor.call_reg(Reg::Rax);
        // rax = valor int, xmm0 = valor float → grava no futuro. v0.30.0:
        // sob F_LOCK — a tabela do main é global (qualquer worker conclui
        // futuros de corrotinas de qualquer thread); o await confere done
        // sob o MESMO lock (sem lost wakeup). r8 = fut (sobrevive ao lock,
        // que clobbera rax/r11).
        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rax);
        self.emissor.movq_reg_xmm(Reg::Rcx, 0);
        self.emissor.mov_reg_mem(Reg::R8, Reg::R12, 200); // futuro_id
        self.emissor.mov_reg_imm64(Reg::R9, 32);
        self.emissor.imul_reg_reg(Reg::R8, Reg::R9);
        self.emitir_sched(Reg::R9, Self::G_FUTUROS);
        self.emissor.add_reg_reg(Reg::R8, Reg::R9);
        self.emitir_lock_pool(Self::F_LOCK);
        self.emissor.mov_mem_reg(Reg::R8, 0, Reg::Rdx);
        self.emissor.mov_mem_reg(Reg::R8, 8, Reg::Rcx);
        self.emissor.mov_reg_imm64(Reg::Rdx, 1);
        self.emissor.mov_mem_reg(Reg::R8, 16, Reg::Rdx); // done = 1
        // acorda o aguardador, se houver (lido sob lock; acorda DEPOIS de
        // soltá-lo — sem locks aninhados). v0.30.0: se o aguardador é o
        // main_coro (r15 == base do main), o wake vai para WAKE (o contexto
        // da main só retoma na thread do main — workers nunca o tocam).
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::R8, 24);
        self.emitir_unlock_pool(Self::F_LOCK);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        let rot_sem_ag = self.emissor.rotulo_unico("tr_sem_ag");
        let rot_ag_enq = self.emissor.rotulo_unico("tr_ag_enq");
        let rot_ag_fim = self.emissor.rotulo_unico("tr_ag_fim");
        self.emissor.jcc_alvo(Cond::E, &rot_sem_ag);
        self.emitir_global(Reg::R11, 0);
        self.emissor.cmp_reg_reg(Reg::R15, Reg::R11);
        self.emissor.jcc_alvo(Cond::Ne, &rot_ag_enq); // isolate → fila local
        self.emitir_sched(Reg::R10, Self::G_CORO_PRINC);
        self.emissor.mov_reg_mem(Reg::R10, Reg::R10, 0);
        self.emissor.cmp_reg_reg(Reg::Rcx, Reg::R10);
        self.emissor.jcc_alvo(Cond::Ne, &rot_ag_enq); // corrotina comum → pool
        self.emitir_pool_global(Reg::R11, Self::WAKE);
        self.emissor.mov_mem_reg(Reg::R11, 0, Reg::Rcx);
        self.emissor.jmp_alvo(&rot_ag_fim);
        self.emissor.rotulo(&rot_ag_enq);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rcx);
        self.emissor.call_alvo("_fib_enfileirar");
        self.emissor.rotulo(&rot_ag_fim);
        self.emissor.rotulo(&rot_sem_ag);
        // vivas-- (v0.30.0: de nível main no POOL_VIVAS — atômico, drena em
        // workers; isolates no bloco).
        self.emitir_global(Reg::R11, 0);
        self.emissor.cmp_reg_reg(Reg::R15, Reg::R11);
        let rot_vivas_loc = self.emissor.rotulo_unico("tr_vivas_loc");
        let rot_vivas_fim = self.emissor.rotulo_unico("tr_vivas_fim");
        self.emissor.jcc_alvo(Cond::Ne, &rot_vivas_loc); // isolate
        self.emitir_pool_global(Reg::Rax, Self::P_VIVAS);
        self.emissor.lock_decq_mem64(Reg::Rax, 0);
        self.emissor.jmp_alvo(&rot_vivas_fim);
        self.emissor.rotulo(&rot_vivas_loc);
        self.emitir_sched(Reg::Rax, Self::G_VIVAS);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rax, 0);
        self.emissor.dec_reg(Reg::Rcx);
        self.emissor.mov_mem_reg(Reg::Rax, 0, Reg::Rcx);
        self.emissor.rotulo(&rot_vivas_fim);
        // devolve o controle ao loop que desenfileirou esta corotina
        // (v0.30.0: loop_ctx — wait-loop do main, worker ou agendador do
        // isolate; a corotina não volta mais).
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::R12);
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::R12, Self::LOOP_CTX_OFF as i32);
        self.emissor.call_alvo("_fib_trocar_contexto");
    }

    // --------- Canais CSP (canal_novo / send / recv) ---------

    /// `_fib_is_current_isolate() -> rax`: 1 se a execução corrente pertence
    /// a um isolate, 0 caso contrário (v0.24.0; v0.26.0: detecção via r15).
    /// r15 guarda a base do estado de escalonamento — o BSS do main ou o
    /// bloco do isolate — e é salvo/restaurado na troca de contexto (ctx[40]),
    /// então funciona dentro de corrotinas (onde a cadeia de `rbp` é cortada
    /// pelo trampolim). r15 diferente da base do main ⟺ isolate.
    fn emitir_rotina_is_current_isolate(&mut self) {
        self.rotulo_auxiliar("_fib_is_current_isolate");
        self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
        self.emitir_global(Reg::R11, 0); // r11 = base do main (BSS)
        self.emissor.cmp_reg_reg(Reg::R15, Reg::R11);
        self.emissor.setcc_reg8(Reg::Rax, Cond::Ne);
        self.emissor.movzx_eax_al();
        self.emissor.ret();
    }

    /// `_fib_canal_novo() -> rax = canal`: aloca {buf, len, cap, esperando,
    /// entregue, esperando_sched} (48 bytes) zerado. `esperando_sched` é a
    /// base (r15) do escalonador do receptor suspenso (v0.26.0) — o send só
    /// faz rendezvous com emissor do mesmo escalonador.
    fn emitir_rotina_canal_novo(&mut self) {
        self.rotulo_auxiliar("_fib_canal_novo");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        self.emissor.mov_reg_imm32(Reg::Rsi, 48);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_calloc");
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_fib_canal_enviar(rdi = canal, rsi = valor)`: se há receptor suspenso,
    /// entrega direta (rendezvous) e o acorda; senão bufferiza (crescendo).
    fn emitir_rotina_canal_enviar(&mut self) {
        self.rotulo_auxiliar("_fib_canal_enviar");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x30]); // sub rsp, 48
        // Slots: -8 canal, -16 valor, -32 novo buffer, -40 nova capacidade.
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rdi); // canal
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rsi); // valor

        self.emitir_lock_canais();

        // v0.26.0: rendezvous só quando o receptor suspenso pertence ao
        // MESMO escalonador (esperando_sched == r15 — mesma thread):
        // enfileirar toca a própria fila (seguro). Receptor de outro
        // escalonador (main ↔ isolate) só bufferiza — enfileirar na fila de
        // outra thread seria corrida. Mesma semântica da VM (send entrega ao
        // receptor local; caso contrário bufferiza e acorda).
        let rot_buf = self.emissor.rotulo_unico("can_buf");
        let rot_ret = self.emissor.rotulo_unico("can_ret");
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rdi, 24); // esperando
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::E, &rot_buf);
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rdi, 40); // esperando_sched
        self.emissor.cmp_reg_reg(Reg::R15, Reg::Rdx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_buf);
        // Rendezvous (mesmo escalonador): entregue = valor; esperando = 0;
        // solta o lock antes de acordar (enfileirar toca as filas do
        // escalonador — fora do lock).
        self.emissor.mov_mem_reg(Reg::Rdi, 32, Reg::Rsi); // entregue = valor
        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rcx); // coro receptora
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -8); // canal
        self.emissor.mov_reg_imm64(Reg::Rcx, 0);
        self.emissor.mov_mem_reg(Reg::Rdi, 24, Reg::Rcx); // esperando = 0
        self.emitir_unlock_canais();
        // v0.30.0 Etapa 2: receptora == main_coro (nível main) → WAKE (o
        // contexto da main só retoma na thread do main); demais receptoras
        // → enfileirar (pool ou fila local, conforme r15 — enfileirar
        // ramifica). rdx = receptora (sobrevive ao unlock).
        self.emitir_global(Reg::R11, 0);
        self.emissor.cmp_reg_reg(Reg::R15, Reg::R11);
        let rot_can_wake_enq = self.emissor.rotulo_unico("can_wake_enq");
        let rot_can_wake_fim = self.emissor.rotulo_unico("can_wake_fim");
        self.emissor.jcc_alvo(Cond::Ne, &rot_can_wake_enq); // isolate → enfileira
        self.emitir_sched(Reg::R10, Self::G_CORO_PRINC);
        self.emissor.mov_reg_mem(Reg::R10, Reg::R10, 0);
        self.emissor.cmp_reg_reg(Reg::Rdx, Reg::R10);
        self.emissor.jcc_alvo(Cond::Ne, &rot_can_wake_enq); // corrotina → enfileira
        self.emitir_pool_global(Reg::R11, Self::WAKE);
        self.emissor.mov_mem_reg(Reg::R11, 0, Reg::Rdx);
        self.emissor.jmp_alvo(&rot_can_wake_fim);
        self.emissor.rotulo(&rot_can_wake_enq);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rdx);
        self.emissor.call_alvo("_fib_enfileirar");
        self.emissor.rotulo(&rot_can_wake_fim);
        self.emissor.jmp_alvo(&rot_ret);

        // Bufferiza, crescendo o buffer se necessário (sob lock).
        self.emissor.rotulo(&rot_buf);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -8); // canal
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 8); // len
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, -8); // canal
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rdx, 16); // cap
        self.emissor.cmp_reg_reg(Reg::Rcx, Reg::Rdx);
        let rot_espaco = self.emissor.rotulo_unico("can_esp");
        self.emissor.jcc_alvo(Cond::L, &rot_espaco);
        // cresce: newcap = (cap == 0 ? 8 : cap * 2); newbuf = malloc(newcap * 8)
        self.emissor.mov_reg_mem(Reg::R8, Reg::Rbp, -8);
        self.emissor.mov_reg_mem(Reg::R8, Reg::R8, 16); // cap
        self.emissor.test_reg_reg(Reg::R8, Reg::R8);
        let rot_cap2 = self.emissor.rotulo_unico("can_cap2");
        self.emissor.jcc_alvo(Cond::Ne, &rot_cap2);
        self.emissor.mov_reg_imm32(Reg::R8, 8);
        self.emissor.jmp_alvo(&rot_espaco);
        self.emissor.rotulo(&rot_cap2);
        self.emissor.add_reg_reg(Reg::R8, Reg::R8); // cap * 2
        self.emissor.rotulo(&rot_espaco);
        self.emissor.mov_mem_reg(Reg::Rbp, -40, Reg::R8); // nova capacidade
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::R8);
        self.emissor.shl_reg_imm8(Reg::Rdi, 3);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_alloc"); // rax = novo buffer (CAS atômico)
        self.emissor.mov_mem_reg(Reg::Rbp, -32, Reg::Rax);
        // copia `len` elementos do buffer antigo para o novo
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -8); // canal
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rcx, 0); // src = buf antigo
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -32); // dest = novo
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 8); // len
        let rot_cp = self.emissor.rotulo_unico("can_cp");
        let rot_cp_fim = self.emissor.rotulo_unico("can_cp_fim");
        self.emissor.rotulo(&rot_cp);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::E, &rot_cp_fim);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rsi, 0);
        self.emissor.mov_mem_reg(Reg::Rdi, 0, Reg::Rax);
        self.emissor.add_reg_imm32(Reg::Rsi, 8);
        self.emissor.add_reg_imm32(Reg::Rdi, 8);
        self.emissor.dec_reg(Reg::Rcx);
        self.emissor.jmp_alvo(&rot_cp);
        self.emissor.rotulo(&rot_cp_fim);
        // canal->buf = novo; canal->cap = nova capacidade; buf[len] = valor; len++
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -8); // canal
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, -32); // novo buffer
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rdx);
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, -40); // nova cap
        self.emissor.mov_mem_reg(Reg::Rcx, 16, Reg::Rdx);
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rcx, 0); // buf
        self.emissor.mov_reg_mem(Reg::R8, Reg::Rcx, 8); // len
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, -16); // valor
        self.emissor.mov_reg_reg(Reg::R9, Reg::R8);
        self.emissor.shl_reg_imm8(Reg::R9, 3);
        self.emissor.add_reg_reg(Reg::Rdx, Reg::R9);
        self.emissor.mov_mem_reg(Reg::Rdx, 0, Reg::Rsi); // buf[len] = valor
        self.emissor.inc_reg(Reg::R8);
        self.emissor.mov_mem_reg(Reg::Rcx, 8, Reg::R8); // len++
        self.emitir_unlock_canais();
        self.emissor.rotulo(&rot_ret);
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_fib_canal_receber(rdi = canal) -> rax = valor`: lê o primeiro elemento
    /// do buffer; se vazio, suspende a corotina até um `send` entregá-lo.
    fn emitir_rotina_canal_receber(&mut self) {
        self.rotulo_auxiliar("_fib_canal_receber");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x40]); // sub rsp, 64
        // Slots: -8 canal, -16 é_isolante, -24 tv_sec, -32 tv_nsec.
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rdi); // canal
        self.emissor.call_alvo("_fib_is_current_isolate");
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rax);

        let rot_topo = self.emissor.rotulo_unico("can_rec_topo");
        let rot_vazio = self.emissor.rotulo_unico("can_rec_vazio");
        let rot_poll = self.emissor.rotulo_unico("can_rec_poll");
        let rot_susp = self.emissor.rotulo_unico("can_rec_susp");
        let rot_fim = self.emissor.rotulo_unico("can_rec_fim");

        self.emissor.rotulo(&rot_topo);
        self.emitir_lock_canais();
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -8); // canal
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 8); // len
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::E, &rot_vazio);
        // Buffer não vazio: v = buf[0]; desloca os demais; len--. (sob lock)
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rdi, 0); // buf
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rcx, 0); // v = buf[0]
        self.emissor.mov_reg_mem(Reg::R8, Reg::Rdi, 8); // len
        self.emissor.dec_reg(Reg::R8); // len - 1 iterações
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rcx);
        self.emissor.add_reg_imm32(Reg::Rsi, 8); // src = buf + 1
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rcx); // dest = buf
        let rot_cp = self.emissor.rotulo_unico("can_rec_cp");
        let rot_cp_fim = self.emissor.rotulo_unico("can_rec_cp_fim");
        self.emissor.rotulo(&rot_cp);
        self.emissor.test_reg_reg(Reg::R8, Reg::R8);
        self.emissor.jcc_alvo(Cond::E, &rot_cp_fim);
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rsi, 0);
        self.emissor.mov_mem_reg(Reg::Rdi, 0, Reg::Rdx);
        self.emissor.add_reg_imm32(Reg::Rsi, 8);
        self.emissor.add_reg_imm32(Reg::Rdi, 8);
        self.emissor.dec_reg(Reg::R8);
        self.emissor.jmp_alvo(&rot_cp);
        self.emissor.rotulo(&rot_cp_fim);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -8); // canal
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rcx, 8); // len
        self.emissor.dec_reg(Reg::Rdx);
        self.emissor.mov_mem_reg(Reg::Rcx, 8, Reg::Rdx); // len--
        self.emitir_unlock_canais();
        self.emissor.jmp_alvo(&rot_fim);

        // Vazio: solta o lock e decide a espera.
        self.emissor.rotulo(&rot_vazio);
        self.emitir_unlock_canais();
        // Escalonador próprio com corrotina na fila → suspende (rendezvous
        // CSP com o emissor do MESMO escalonador — semântica da VM; vale
        // também dentro de isolates desde a v0.26.0, cada um com filas e
        // contextos próprios via r15).
        self.emitir_sched(Reg::Rcx, Self::G_FILA_TAM);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_susp);
        // Isolate sem corrotina local: polling — a mensagem de outro
        // escalonador chega ao buffer, e ninguém acorda corrotina suspensa
        // entre threads (só o próprio escalonador a enfileira).
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -16);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_poll);
        // Main sem corrotina rodável: com isolates vivos → polling (a
        // mensagem pode vir de outro isolate); senão → suspende (legado).
        self.emitir_heap_global(Reg::Rcx, Self::HEAP_VIVOS);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_poll);
        self.emissor.jmp_alvo(&rot_susp);

        // Polling: nanosleep(100µs) + recheck sob lock (sem lock durante o
        // sono — outra thread precisa poder entregar).
        self.emissor.rotulo(&rot_poll);
        self.emissor.mov_reg_imm32(Reg::Rax, 0);
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rax); // tv_sec = 0
        self.emissor.mov_reg_imm32(Reg::Rax, 100000);
        self.emissor.mov_mem_reg(Reg::Rbp, -32, Reg::Rax); // tv_nsec = 100µs
        self.emissor.lea(Reg::Rdi, Reg::Rbp, -24);
        self.emissor.xor_reg_reg(Reg::Rsi, Reg::Rsi);
        if self.formato == FormatoObjeto::Macho64 {
            self.garantir_externo("nanosleep");
            self.emissor.call_alvo("__plt_nanosleep");
        } else {
            self.emissor.mov_reg_imm32(Reg::Rax, 35); // SYS_nanosleep
            self.emissor.syscall();
        }
        self.emissor.jmp_alvo(&rot_topo);

        // Suspenso (v0.30.0): canal->esperando = aguardador (r12 — corrotina
        // em execução; na main, r12 == 0 sentinela → o coro principal do
        // bloco); esperando_sched = base (r15) — o send só faz rendezvous
        // com emissor do mesmo escalonador. para = loop_ctx da corotina ou o
        // ctx AGEND corrente (main/alvo de isolate). Retomado: entregue.
        self.emissor.rotulo(&rot_susp);
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -8); // canal (recarrega)
        self.emissor.test_reg_reg(Reg::R12, Reg::R12);
        let rot_aguar_fim = self.emissor.rotulo_unico("cr_aguar_fim");
        let rot_aguar_join = self.emissor.rotulo_unico("cr_aguar_join");
        self.emissor.jcc_alvo(Cond::Ne, &rot_aguar_fim); // corrotina → r12
        self.emitir_sched(Reg::Rcx, Self::G_CORO_PRINC); // main: deref
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rcx, 0);
        self.emissor.jmp_alvo(&rot_aguar_join);
        self.emissor.rotulo(&rot_aguar_fim);
        self.emissor.mov_reg_reg(Reg::Rcx, Reg::R12);
        self.emissor.rotulo(&rot_aguar_join);
        self.emissor.mov_mem_reg(Reg::Rdi, 24, Reg::Rcx); // esperando = aguardador
        self.emissor.mov_mem_reg(Reg::Rdi, 40, Reg::R15); // esperando_sched
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rcx); // de = quadro do aguardador
        self.emissor.test_reg_reg(Reg::R12, Reg::R12);
        let rot_rec_para_main = self.emissor.rotulo_unico("cr_para_main");
        let rot_rec_para_fim = self.emissor.rotulo_unico("cr_para_fim");
        // r12 == 0 (main/alvo de isolate) → ctx AGEND; corrotina → loop_ctx.
        self.emissor.jcc_alvo(Cond::E, &rot_rec_para_main);
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::R12, Self::LOOP_CTX_OFF as i32);
        self.emissor.jmp_alvo(&rot_rec_para_fim);
        self.emissor.rotulo(&rot_rec_para_main);
        self.emitir_sched(Reg::Rsi, Self::G_CTX_AGEND);
        self.emissor.rotulo(&rot_rec_para_fim);
        self.emissor.call_alvo("_fib_trocar_contexto");
        // Retomado: o valor entregue está em canal->entregue.
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -8); // canal
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rcx, 32); // entregue
        self.emissor.rotulo(&rot_fim);
        self.emissor.leave();
        self.emissor.ret();
    }

    // --------- Heap freestanding: bump allocator sobre mmap (ELF) ---------

    /// `_fib_heap_init()`: reserva a região do heap via `mmap` (Linux/ELF).
    fn emitir_rotina_heap_init(&mut self) {
        self.rotulo_auxiliar("_fib_heap_init");
        // mmap(0, HEAP_SIZE, PROT_READ|PROT_WRITE, MAP_PRIVATE|MAP_ANONYMOUS, -1, 0)
        self.emissor.xor_reg_reg(Reg::Rdi, Reg::Rdi); // addr = 0
        self.emissor.mov_reg_imm64(Reg::Rsi, Self::HEAP_SIZE); // len
        self.emissor.mov_reg_imm32(Reg::Rdx, 3); // prot RW
        self.emissor.mov_reg_imm32(Reg::R10, 0x22); // PRIVATE | ANONYMOUS
        self.emissor.mov_reg_imm64(Reg::R8, u64::MAX); // fd = -1
        self.emissor.xor_reg_reg(Reg::R9, Reg::R9); // offset = 0
        self.emissor.mov_reg_imm32(Reg::Rax, 9); // SYS_mmap
        self.emissor.syscall();
        // mmap retorna endereço (positivo) ou -errno (negativo) em erro.
        let rot_ok = self.emissor.rotulo_unico("heap_ok");
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ns, &rot_ok);
        self.emitir_string_ptr(Reg::Rdi, "fib: mmap do heap falhou\n");
        self.precisa_abort = true;
        self.emissor.call_alvo("_fib_abort");
        self.emissor.rotulo(&rot_ok);
        // g_heap_top = rax; g_heap_end = rax + HEAP_SIZE
        self.emitir_heap_global(Reg::Rcx, Self::HEAP_TOP);
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rax);
        self.emitir_heap_global(Reg::Rcx, Self::HEAP_END);
        self.emissor.lea(Reg::Rdx, Reg::Rax, Self::HEAP_SIZE as i32);
        self.emissor.mov_mem_reg(Reg::Rcx, 0, Reg::Rdx);
        self.emissor.ret();
    }

    /// `_fib_alloc(rdi = size) -> rax`: aloca `size` bytes (alinhados a 16) do
    /// heap. No ELF usa o bump allocator sobre a região mmap (freestanding,
    /// sem libc); no Mach-O delega para o `malloc` do libSystem (tail-jump),
    /// pois syscalls diretas são bloqueadas no macOS.
    fn emitir_rotina_fib_alloc(&mut self) {
        if self.formato == FormatoObjeto::Macho64 {
            self.garantir_externo("malloc");
            self.rotulo_auxiliar("_fib_alloc");
            self.emissor.jmp_alvo("__plt_malloc");
            return;
        }
        self.rotulo_auxiliar("_fib_alloc");
        // v0.24.0: bump atômico (CAS) — isolates concorrentes alocam sem
        // lock: `lock cmpxchg` em g_heap_top com retry. (macOS delega para
        // o malloc do libSystem, que já é thread-safe.)
        //
        // Inicializa o heap na primeira alocação (sob o spinlock — evita
        // mmap duplo; o rdi/tamanho é preservado na pilha pois
        // _fib_heap_init o clobbera).
        self.emitir_heap_global(Reg::R11, Self::HEAP_TOP);
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::R11, 0);
        self.emissor.test_reg_reg(Reg::Rdx, Reg::Rdx);
        let rot_noinit = self.emissor.rotulo_unico("alloc_noinit");
        self.emissor.jcc_alvo(Cond::Ne, &rot_noinit);
        self.emitir_lock_canais();
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::R11, 0); // recheck sob lock
        self.emissor.test_reg_reg(Reg::Rdx, Reg::Rdx);
        let rot_recheck = self.emissor.rotulo_unico("alloc_recheck");
        self.emissor.jcc_alvo(Cond::Ne, &rot_recheck);
        self.emissor.add_reg_imm32(Reg::Rsp, -16);
        self.emissor.mov_mem_reg(Reg::Rsp, 0, Reg::Rdi);
        self.emissor.call_alvo("_fib_heap_init");
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rsp, 0);
        self.emissor.add_reg_imm32(Reg::Rsp, 16);
        self.emissor.rotulo(&rot_recheck);
        self.emitir_unlock_canais();
        self.emissor.rotulo(&rot_noinit);

        // r11 = &top; r9 = end (carregados uma vez — estáveis após o init).
        self.emitir_heap_global(Reg::R11, Self::HEAP_TOP);
        self.emitir_heap_global(Reg::R10, Self::HEAP_END);
        self.emissor.mov_reg_mem(Reg::R9, Reg::R10, 0);

        let rot_cas = self.emissor.rotulo_unico("alloc_cas");
        let rot_retry = self.emissor.rotulo_unico("alloc_retry");
        let rot_oom = self.emissor.rotulo_unico("alloc_oom");
        self.emissor.rotulo(&rot_cas);
        // rax = esperado = top atual; r8 = novo top = align16(top + size).
        self.emissor.mov_reg_mem(Reg::Rax, Reg::R11, 0);
        self.emissor.mov_reg_reg(Reg::R8, Reg::Rax);
        self.emissor.add_reg_reg(Reg::R8, Reg::Rdi);
        self.emissor.and_reg_imm32(Reg::R8, -16i32);
        self.emissor.cmp_reg_reg(Reg::R8, Reg::R9);
        self.emissor.jcc_alvo(Cond::A, &rot_oom); // novo top > end → OOM
        // CAS: [top] == rax → [top] = r8 (ZF=1, sucesso); senão rax = [top]
        // (ZF=0, outro isolate moveu o top → retry).
        self.emissor.lock_cmpxchg_mem64(Reg::R11, 0, Reg::R8);
        self.emissor.jcc_alvo(Cond::Ne, &rot_retry);
        self.emissor.ret(); // rax = top antigo = região alocada
        self.emissor.rotulo(&rot_retry);
        self.emissor.pause();
        self.emissor.jmp_alvo(&rot_cas);
        self.emissor.rotulo(&rot_oom);
        self.emitir_string_ptr(Reg::Rdi, "fib: heap esgotado\n");
        self.precisa_abort = true;
        self.emissor.call_alvo("_fib_abort");
    }

    /// `_fib_calloc(rdi = count, rsi = size) -> rax`: aloca e zera. No ELF usa
    /// o bump allocator + `rep stosb`; no Mach-O delega para o `calloc`.
    fn emitir_rotina_fib_calloc(&mut self) {
        if self.formato == FormatoObjeto::Macho64 {
            self.garantir_externo("calloc");
            self.rotulo_auxiliar("_fib_calloc");
            self.emissor.jmp_alvo("__plt_calloc");
            return;
        }
        self.rotulo_auxiliar("_fib_calloc");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x20]); // sub rsp, 32
        // Slots: -8 count, -16 size, -24 ptr
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rdi);
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rsi);
        self.emissor.mov_reg_reg(Reg::Rax, Reg::Rdi);
        self.emissor.imul_reg_reg(Reg::Rax, Reg::Rsi); // total = count * size
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.call_alvo("_fib_alloc"); // rax = ptr
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rax);
        // zera [ptr .. ptr+total)
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax); // dst
        self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax); // al = 0
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -8); // count
        self.emissor.mov_reg_mem(Reg::Rdx, Reg::Rbp, -16); // size
        self.emissor.imul_reg_reg(Reg::Rcx, Reg::Rdx); // rcx = total
        self.emissor.bytes(&[0xF3, 0xAA]); // rep stosb
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -24); // retorna ptr
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_fib_aguardar_todas()`: chamada no fim da main — entrega o controle ao
    /// agendador até todas as corotinas concluírem (fire-and-forget).
    fn emitir_rotina_aguardar_todas(&mut self) {
        self.rotulo_auxiliar("_fib_aguardar_todas");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        let rot_fim = self.emissor.rotulo_unico("ag_todas_fim");
        // v0.30.0: corrotinas de nível main vivem no POOL_VIVAS (global);
        // isolates, no bloco (r15).
        self.emitir_global(Reg::R11, 0);
        self.emissor.cmp_reg_reg(Reg::R15, Reg::R11);
        let rot_vivas_loc = self.emissor.rotulo_unico("ag_todas_vloc");
        let rot_vivas_fim = self.emissor.rotulo_unico("ag_todas_vfim");
        self.emissor.jcc_alvo(Cond::Ne, &rot_vivas_loc); // isolate
        self.emitir_pool_global(Reg::Rax, Self::P_VIVAS);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emissor.jmp_alvo(&rot_vivas_fim);
        self.emissor.rotulo(&rot_vivas_loc);
        self.emitir_sched(Reg::Rax, Self::G_VIVAS);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emissor.rotulo(&rot_vivas_fim);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::E, &rot_fim);
        // v0.30.0: drain do main marca DRAIN — o wait-loop (worker 0), com a
        // fila vazia e nenhuma corotina viva do pool, devolve o controle à
        // main. Isolates: o loop_agendador do bloco já drena (vivas locais).
        self.emitir_global(Reg::R11, 0);
        self.emissor.cmp_reg_reg(Reg::R15, Reg::R11);
        let rot_sem_drain = self.emissor.rotulo_unico("ag_todas_sd");
        self.emissor.jcc_alvo(Cond::Ne, &rot_sem_drain); // isolate
        self.emitir_pool_global(Reg::Rax, Self::DRAIN);
        self.emissor.mov_reg_imm64(Reg::Rdx, 1);
        self.emissor.mov_mem_reg(Reg::Rax, 0, Reg::Rdx);
        self.emissor.rotulo(&rot_sem_drain);
        self.emitir_sched(Reg::Rax, Self::G_CORO_PRINC);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emitir_sched(Reg::Rsi, Self::G_CTX_AGEND);
        self.emissor.call_alvo("_fib_trocar_contexto");
        self.emissor.rotulo(&rot_fim);
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_array_empurrar(rdi = old_hdr, rsi = valor) -> rax = new_hdr`: retorna
    /// um NOVO array (cabeçalho + buffer) com os elementos antigos copiados e
    /// `valor` acrescentado — semântica de valor da VM (o array original não é
    /// alterado).
    fn emitir_rotina_array_empurrar(&mut self) {
        self.rotulo_auxiliar("_array_empurrar");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x50]); // sub rsp, 80
        // Slots: -8 old_hdr, -16 valor, -24 len, -32 old_data, -40 new_hdr,
        //        -48 new_data, -56 new_len.
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rdi);
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rsi);

        // len = [old_hdr + 8]
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -8);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 8);
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rax);
        // old_data = [old_hdr + 0]
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -8);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rax, 0);
        self.emissor.mov_mem_reg(Reg::Rbp, -32, Reg::Rax);
        // new_len = len + 1
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -24);
        self.emissor.inc_reg(Reg::Rax);
        self.emissor.mov_mem_reg(Reg::Rbp, -56, Reg::Rax);

        // new_hdr = malloc(24)
        self.emissor.mov_reg_imm32(Reg::Rdi, 24);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_alloc");
        self.emissor.mov_mem_reg(Reg::Rbp, -40, Reg::Rax);

        // new_data = malloc(new_len * 8)
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -56);
        self.emissor.shl_reg_imm8(Reg::Rax, 3);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_alloc");
        self.emissor.mov_mem_reg(Reg::Rbp, -48, Reg::Rax);

        // Copia `len` elementos de old_data para new_data.
        self.emissor.mov_reg_mem(Reg::R8, Reg::Rbp, -32);  // r8 = old_data
        self.emissor.mov_reg_mem(Reg::R9, Reg::Rbp, -48);  // r9 = new_data
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -24); // rcx = len
        let rot_cp = self.emissor.rotulo_unico("aemp_cp");
        let rot_cp_fim = self.emissor.rotulo_unico("aemp_cp_fim");
        self.emissor.rotulo(&rot_cp);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::E, &rot_cp_fim);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::R8, 0);
        self.emissor.mov_mem_reg(Reg::R9, 0, Reg::Rax);
        self.emissor.add_reg_imm32(Reg::R8, 8);
        self.emissor.add_reg_imm32(Reg::R9, 8);
        self.emissor.dec_reg(Reg::Rcx);
        self.emissor.jmp_alvo(&rot_cp);
        self.emissor.rotulo(&rot_cp_fim);

        // r9 agora aponta para new_data + len*8: grava o valor ali.
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -16);
        self.emissor.mov_mem_reg(Reg::R9, 0, Reg::Rax);

        // Preenche o cabeçalho: data, len, cap.
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -40); // new_hdr
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -48); // new_data
        self.emissor.mov_mem_reg(Reg::Rax, 0, Reg::Rcx);
        self.emissor.mov_reg_mem(Reg::Rcx, Reg::Rbp, -56); // new_len
        self.emissor.mov_mem_reg(Reg::Rax, 8, Reg::Rcx);
        self.emissor.mov_mem_reg(Reg::Rax, 16, Reg::Rcx);

        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -40);
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_frac_para_string(rdi = frac) -> rax = *char`: imprime a parte
    /// fracionária com exatamente 10 dígitos (zeros à esquerda) e remove os
    /// zeros à direita — o mesmo trim de `formatar_float` da VM. `frac` deve
    /// ser != 0 (o chamador trata o caso de fração nula).
    fn emitir_rotina_frac_para_string(&mut self) {
        self.rotulo_auxiliar("_frac_para_string");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x30]); // sub rsp, 48
        // Slots: -8..-17 dígitos (10 bytes, LSB-first), -32 buf, -40 frac.
        self.emissor.mov_mem_reg(Reg::Rbp, -40, Reg::Rdi); // salva frac

        // buf = malloc(11)
        self.emissor.mov_reg_imm32(Reg::Rdi, 11);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_fib_alloc");
        self.emissor.mov_mem_reg(Reg::Rbp, -32, Reg::Rax);

        // 10 dígitos LSB-first: temp[0] em [rbp-8], ..., temp[9] em [rbp-17].
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -40);
        self.emissor.mov_reg_imm32(Reg::R10, 10);
        self.emissor.lea(Reg::Rsi, Reg::Rbp, -7); // escreve com dec antes do store
        self.emissor.mov_reg_imm32(Reg::Rcx, 10);
        let rot_d = self.emissor.rotulo_unico("frc_dig");
        self.emissor.rotulo(&rot_d);
        self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.div_reg(Reg::R10);
        self.emissor.add_reg8_imm8(Reg::Rdx, b'0');
        self.emissor.dec_reg(Reg::Rsi);
        self.emissor.mov_mem8_reg(Reg::Rsi, 0, Reg::Rdx);
        self.emissor.dec_reg(Reg::Rcx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_d);

        // Acha o primeiro dígito não-zero do LSB para o MSB (rsi = temp[0] em
        // [rbp-8], andando para trás): tudo abaixo desse índice é zero e é o
        // que o trim remove.
        let rot_scan = self.emissor.rotulo_unico("frc_scan");
        let rot_scan_fim = self.emissor.rotulo_unico("frc_scan_fim");
        self.emissor.mov_reg_imm32(Reg::Rcx, 10);
        self.emissor.lea(Reg::Rsi, Reg::Rbp, -8);
        self.emissor.rotulo(&rot_scan);
        self.emissor.movzx8_reg_mem(Reg::Rax, Reg::Rsi, 0);
        self.emissor.cmp_reg_imm32(Reg::Rax, b'0' as i32);
        self.emissor.jcc_alvo(Cond::Ne, &rot_scan_fim);
        self.emissor.dec_reg(Reg::Rsi);
        self.emissor.dec_reg(Reg::Rcx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_scan);
        self.emissor.rotulo(&rot_scan_fim);

        // m = (rbp-8) - rsi; len = 10 - m; início da cópia = temp[9] ([rbp-17]).
        let rot_cp = self.emissor.rotulo_unico("frc_cp");
        let rot_cp_fim = self.emissor.rotulo_unico("frc_cp_fim");
        self.emissor.lea(Reg::Rcx, Reg::Rbp, -8);
        self.emissor.sub_reg_reg(Reg::Rcx, Reg::Rsi); // rcx = m
        self.emissor.mov_reg_imm32(Reg::Rdx, 10);
        self.emissor.sub_reg_reg(Reg::Rdx, Reg::Rcx); // rdx = len = 10 - m
        self.emissor.lea(Reg::Rsi, Reg::Rbp, -17);    // rsi = temp[9] (MSB)
        self.emissor.mov_reg_reg(Reg::Rcx, Reg::Rdx); // rcx = len
        self.emissor.mov_reg_mem(Reg::R8, Reg::Rbp, -32); // r8 = buf
        self.emissor.rotulo(&rot_cp);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::E, &rot_cp_fim);
        self.emissor.movzx8_reg_mem(Reg::Rax, Reg::Rsi, 0);
        self.emissor.mov_mem8_reg(Reg::R8, 0, Reg::Rax);
        self.emissor.inc_reg(Reg::Rsi);
        self.emissor.inc_reg(Reg::R8);
        self.emissor.dec_reg(Reg::Rcx);
        self.emissor.jmp_alvo(&rot_cp);
        self.emissor.rotulo(&rot_cp_fim);
        // NUL após os dígitos (r8 = buf + len).
        self.emissor.mov_mem8_imm(Reg::R8, 0, 0);

        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -32);
        self.emissor.leave();
        self.emissor.ret();
    }

    /// `_float_para_string(xmm0 = f64) -> rax = *char`: formatação limpa
    /// (arredonda para 10 casas, remove zeros à direita), mesma matemática de
    /// `formatar_float` da VM. NaN → "NaN", infinito → "inf"/"-inf".
    fn emitir_rotina_float_para_string(&mut self) {
        self.rotulo_auxiliar("_float_para_string");
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x30]); // sub rsp, 48
        // Slots: -8 scaled, -16 sinal (byte), -24 resultado, -32 frac_str, -40 frac.

        let rot_finito = self.emissor.rotulo_unico("fp_finito");
        let rot_nan = self.emissor.rotulo_unico("fp_nan");
        let rot_inf_pos = self.emissor.rotulo_unico("fp_inf_pos");
        let rot_ret = self.emissor.rotulo_unico("fp_ret");
        const BITS_1E10: u64 = 1e10f64.to_bits();
        const BITS_0_5: u64 = 0.5f64.to_bits();
        const DIV_1E10: u64 = 10_000_000_000;

        // NaN / infinito (expoente todo 1).
        self.emissor.movq_reg_xmm(Reg::Rax, 0);
        self.emissor.mov_reg_reg(Reg::Rcx, Reg::Rax);
        self.emissor.shr_reg_imm8(Reg::Rcx, 52);
        self.emissor.and_reg_imm32(Reg::Rcx, 0x7FF);
        self.emissor.cmp_reg_imm32(Reg::Rcx, 0x7FF);
        self.emissor.jcc_alvo(Cond::Ne, &rot_finito);
        self.emissor.mov_reg_reg(Reg::Rcx, Reg::Rax);
        self.emissor.shl_reg_imm8(Reg::Rcx, 12);
        self.emissor.test_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_nan);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ns, &rot_inf_pos);
        self.emitir_string_ptr(Reg::Rax, "-inf");
        self.emissor.jmp_alvo(&rot_ret);
        self.emissor.rotulo(&rot_inf_pos);
        self.emitir_string_ptr(Reg::Rax, "inf");
        self.emissor.jmp_alvo(&rot_ret);
        self.emissor.rotulo(&rot_nan);
        self.emitir_string_ptr(Reg::Rax, "NaN");
        self.emissor.jmp_alvo(&rot_ret);

        // Finito: t = f * 1e10; scaled = round(t) (metade para longe de zero).
        self.emissor.rotulo(&rot_finito);
        self.emissor.mov_reg_imm64(Reg::Rcx, BITS_1E10);
        self.emissor.movq_xmm_reg(1, Reg::Rcx);
        self.emissor.mulsd(0, 1);
        self.emissor.movq_reg_xmm(Reg::Rax, 0);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_neg_t = self.emissor.rotulo_unico("fp_neg_t");
        let rot_st = self.emissor.rotulo_unico("fp_st");
        self.emissor.jcc_alvo(Cond::S, &rot_neg_t);
        self.emissor.mov_reg_imm64(Reg::Rcx, BITS_0_5);
        self.emissor.movq_xmm_reg(1, Reg::Rcx);
        self.emissor.addsd(0, 1);
        self.emissor.cvttsd2si(Reg::Rax, 0);
        self.emissor.jmp_alvo(&rot_st);
        self.emissor.rotulo(&rot_neg_t);
        self.emissor.mov_reg_imm64(Reg::Rcx, BITS_0_5);
        self.emissor.movq_xmm_reg(1, Reg::Rcx);
        self.emissor.subsd(0, 1);
        self.emissor.cvttsd2si(Reg::Rax, 0);
        self.emissor.rotulo(&rot_st);
        self.emissor.mov_mem_reg(Reg::Rbp, -8, Reg::Rax); // scaled

        // Sinal.
        let rot_pos_s = self.emissor.rotulo_unico("fp_pos_s");
        let rot_sgn_done = self.emissor.rotulo_unico("fp_sgn_done");
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -8);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::Ns, &rot_pos_s);
        self.emissor.mov_mem8_imm(Reg::Rbp, -16, 1);
        self.emissor.jmp_alvo(&rot_sgn_done);
        self.emissor.rotulo(&rot_pos_s);
        self.emissor.mov_mem8_imm(Reg::Rbp, -16, 0);
        self.emissor.rotulo(&rot_sgn_done);

        // abs(scaled); int_part = abs / 1e10; frac = abs % 1e10.
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -8);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_abs_ok = self.emissor.rotulo_unico("fp_abs_ok");
        self.emissor.jcc_alvo(Cond::Ns, &rot_abs_ok);
        self.emissor.neg_reg(Reg::Rax);
        self.emissor.rotulo(&rot_abs_ok);
        self.emissor.mov_reg_imm64(Reg::R10, DIV_1E10);
        self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.div_reg(Reg::R10);
        self.emissor.mov_mem_reg(Reg::Rbp, -40, Reg::Rdx); // frac

        // int_str = _int_para_string(int_part)
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_int_para_string");
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rax); // int_str

        // Sem fração: resultado = (sinal ? "-" + int_str : int_str).
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -40);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_tem_frac = self.emissor.rotulo_unico("fp_tem_frac");
        let rot_sem_frac_ret = self.emissor.rotulo_unico("fp_nsf_ret");
        self.emissor.jcc_alvo(Cond::Ne, &rot_tem_frac);
        self.emissor.movzx8_reg_mem(Reg::Rax, Reg::Rbp, -16);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        self.emissor.jcc_alvo(Cond::E, &rot_sem_frac_ret);
        self.emitir_string_ptr(Reg::Rax, "-");
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, -24);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_str_concat");
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rax);
        self.emissor.rotulo(&rot_sem_frac_ret);
        self.emissor.jmp_alvo(&rot_ret);

        // Com fração: int_str + "." + frac_str (+ "-" na frente).
        self.emissor.rotulo(&rot_tem_frac);
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -40);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_frac_para_string");
        self.emissor.mov_mem_reg(Reg::Rbp, -32, Reg::Rax); // frac_str
        self.emitir_string_ptr(Reg::Rax, ".");
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rax);
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -24);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_str_concat");
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, -32);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_str_concat");
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rax);
        self.emissor.movzx8_reg_mem(Reg::Rax, Reg::Rbp, -16);
        self.emissor.test_reg_reg(Reg::Rax, Reg::Rax);
        let rot_sem_sinal3 = self.emissor.rotulo_unico("fp_ss3");
        self.emissor.jcc_alvo(Cond::E, &rot_sem_sinal3);
        self.emitir_string_ptr(Reg::Rax, "-");
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.mov_reg_mem(Reg::Rsi, Reg::Rbp, -24);
        self.emissor.and_reg_imm32(Reg::Rsp, -16i32);
        self.emissor.call_alvo("_str_concat");
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rax);
        self.emissor.rotulo(&rot_sem_sinal3);

        self.emissor.rotulo(&rot_ret);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -24);
        self.emissor.leave();
        self.emissor.ret();
    }

    fn emitir_rotina_sys_write(&mut self) {
        if self.formato == FormatoObjeto::Macho64 {
            self.emitir_rotina_sys_write_macos();
        } else {
            self.emitir_wrapper_syscall("_sys_write", 1);
        }
    }
    fn emitir_rotina_sys_read(&mut self) {
        if self.formato == FormatoObjeto::Macho64 {
            self.emitir_rotina_sys_read_macos();
        } else {
            self.emitir_wrapper_syscall("_sys_read", 0);
        }
    }
    fn emitir_rotina_sys_exit(&mut self) {
        if self.formato == FormatoObjeto::Macho64 {
            self.emitir_rotina_sys_exit_macos();
        } else if self.usou_async {
            // v0.30.0: exit() builtin com workers do pool → exit_group
            // (encerra as threads; exit mataria só a thread chamadora e o
            // processo viveria para sempre).
            self.emitir_wrapper_syscall("_sys_exit", 231);
        } else {
            self.emitir_wrapper_syscall("_sys_exit", 60);
        }
    }
    fn emitir_rotina_sys_open(&mut self) {
        if self.formato == FormatoObjeto::Macho64 {
            self.emitir_rotina_sys_open_macos();
        } else {
            self.emitir_wrapper_syscall("_sys_open", 2);
        }
    }
    fn emitir_rotina_sys_close(&mut self) {
        if self.formato == FormatoObjeto::Macho64 {
            self.emitir_rotina_sys_close_macos();
        } else {
            self.emitir_wrapper_syscall("_sys_close", 3);
        }
    }
    fn emitir_rotina_sys_mmap(&mut self) {
        if self.formato == FormatoObjeto::Macho64 {
            self.emitir_rotina_sys_mmap_macos();
        } else {
            self.emitir_wrapper_syscall("_sys_mmap", 9);
        }
    }
    fn emitir_rotina_sys_munmap(&mut self) {
        if self.formato == FormatoObjeto::Macho64 {
            self.emitir_rotina_sys_munmap_macos();
        } else {
            self.emitir_wrapper_syscall("_sys_munmap", 11);
        }
    }

    // --------- Rotinas auxiliares macOS (syscalls do macOS) ---------

    /// macOS x86_64 usa números de syscall diferentes do Linux:
    ///   sys_write = 0x2000004
    ///   sys_exit  = 0x2000001
    /// Convenção: rax=número, rdi=arg1, rsi=arg2, rdx=arg3, r10=arg4
    const SYSCALL_BASE_MACOS: u64 = 0x2000_0000;

    fn emitir_rotina_sys_write_macos(&mut self) {
        self.rotulo_auxiliar("_sys_write");
        // Wrapper para write(fd, buf, len) do libSystem (stub PLT).
        self.emissor.call_alvo("__plt_write");
        self.emissor.ret();
    }

    fn emitir_rotina_sys_read_macos(&mut self) {
        self.rotulo_auxiliar("_sys_read");
        self.emissor.mov_reg_imm64(Reg::Rax, Self::SYSCALL_BASE_MACOS + 3);
        self.emissor.mov_reg_imm32(Reg::Rdi, 0); // stdin
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rdi);
        self.emissor.mov_reg_imm32(Reg::Rdx, 0);
        self.emissor.mov_reg_reg(Reg::R10, Reg::Rdx);
        self.emissor.syscall();
        self.emissor.ret();
    }

    fn emitir_rotina_sys_exit_macos(&mut self) {
        self.rotulo_auxiliar("_sys_exit");
        // Wrapper para exit(rdi) do libSystem (stub PLT).
        self.emissor.call_alvo("__plt_exit");
        self.emissor.ret();
    }

    fn emitir_rotina_sys_open_macos(&mut self) {
        self.rotulo_auxiliar("_sys_open");
        self.emissor.mov_reg_imm64(Reg::Rax, Self::SYSCALL_BASE_MACOS + 5);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rdi);
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rsi);
        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.mov_reg_reg(Reg::R10, Reg::R10);
        self.emissor.syscall();
        self.emissor.ret();
    }

    fn emitir_rotina_sys_close_macos(&mut self) {
        self.rotulo_auxiliar("_sys_close");
        self.emissor.mov_reg_imm64(Reg::Rax, Self::SYSCALL_BASE_MACOS + 6);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rdi);
        self.emissor.syscall();
        self.emissor.ret();
    }

    fn emitir_rotina_sys_mmap_macos(&mut self) {
        self.rotulo_auxiliar("_sys_mmap");
        self.emissor.mov_reg_imm64(Reg::Rax, Self::SYSCALL_BASE_MACOS + 0xc5);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rdi);
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rsi);
        self.emissor.mov_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.mov_reg_reg(Reg::R10, Reg::R10);
        self.emissor.mov_reg_reg(Reg::R8, Reg::R8);
        self.emissor.mov_reg_reg(Reg::R9, Reg::R9);
        self.emissor.syscall();
        self.emissor.ret();
    }

    fn emitir_rotina_sys_munmap_macos(&mut self) {
        self.rotulo_auxiliar("_sys_munmap");
        self.emissor.mov_reg_imm64(Reg::Rax, Self::SYSCALL_BASE_MACOS + 0x49);
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rdi);
        self.emissor.mov_reg_reg(Reg::Rsi, Reg::Rsi);
        self.emissor.mov_reg_reg(Reg::R10, Reg::R10);
        self.emissor.syscall();
        self.emissor.ret();
    }

    /// `_start`: ponto de entrada ELF. Alinha a pilha, chama `main` e encerra
    /// com `exit(60)` usando o valor de retorno como código de saída.
    fn emitir_start(&mut self) {
        self.emissor.rotulo("_start");
        self.emissor.xor_reg_reg(Reg::Rbp, Reg::Rbp);
        self.emissor.bytes(&[0x48, 0x83, 0xE4, 0xF0]); // and rsp, -16
        self.emissor.call_alvo("main");
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        // v0.30.0: programas async têm workers do pool (CLONE_THREAD — mesmo
        // grupo): exit_group encerra todos; sem async, exit basta.
        if self.usou_async {
            self.emissor.mov_reg_imm32(Reg::Rax, 231); // SYS_exit_group
        } else {
            self.emissor.mov_reg_imm32(Reg::Rax, 60); // SYS_exit
        }
        self.emissor.syscall();
        self.emissor.bytes(&[0x0F, 0x0B]); // ud2 (exit não retorna)
    }

    // --------- Montagem da tabela de símbolos ---------

    fn construir_symtab(
        &self,
        va_text: u64,
        text_idx: u16,
    ) -> Result<(Vec<u8>, Vec<u8>, u32), String> {
        let mut strtab = vec![0u8];
        let mut syms = vec![0u8; 24]; // símbolo nulo

        let mut qtd_locais: u32 = 0;
        for rotina in &self.rotinas_auxiliares {
            if let Some(off) = self.emissor.posicao_rotulo(rotina) {
                let nome_off = adicionar_nome_strtab(&mut strtab, rotina);
                escrever_simbolo(
                    &mut syms,
                    nome_off,
                    0x02, // STB_LOCAL | STT_FUNC
                    0,
                    text_idx,
                    va_text + off as u64,
                    0,
                );
                qtd_locais += 1;
            }
        }

        // A partir daqui todos os símbolos são globais.
        let sh_info = 1 + qtd_locais;

        let mut adicionar_funcao_global = |syms: &mut Vec<u8>,
                                           strtab: &mut Vec<u8>,
                                           nome: &str,
                                           off: usize| {
            let nome_off = adicionar_nome_strtab(strtab, nome);
            escrever_simbolo(
                syms,
                nome_off,
                0x12, // STB_GLOBAL | STT_FUNC
                0,
                text_idx,
                va_text + off as u64,
                0,
            );
        };

        if let Some(off) = self.emissor.posicao_rotulo("_start") {
            adicionar_funcao_global(&mut syms, &mut strtab, "_start", off);
        } else {
            return Err("rótulo _start não emitido".to_string());
        }
        for funcao in &self.funcoes_definidas {
            let off = self
                .emissor
                .posicao_rotulo(funcao)
                .ok_or_else(|| format!("rótulo da função '{}' não encontrado", funcao))?;
            adicionar_funcao_global(&mut syms, &mut strtab, funcao, off);
        }
        for ext in &self.externas {
            let nome_off = adicionar_nome_strtab(&mut strtab, &ext.nome);
            escrever_simbolo(&mut syms, nome_off, 0x12, 0, 0, 0, 0);
        }

        Ok((syms, strtab, sh_info))
    }

    /// Converte o código gerado em um ELF64 executável para Linux x86_64.
    /// Monta o binário nativo no formato especificado.
    pub fn montar(&self, formato: FormatoObjeto, entrada: &str) -> Result<Vec<u8>, String> {
        crate::native_backend::montar_para_formato(formato, self, entrada)
    }

    /// Escreve o binário nativo em `caminho` com permissão de execução (0755 no Unix).
    pub fn gravar_nativo(
        &self,
        formato: FormatoObjeto,
        caminho: &str,
        entrada: &str,
    ) -> Result<(), String> {
        let binario = self.montar(formato, entrada)?;
        fs::write(caminho, &binario)
            .map_err(|e| format!("erro ao gravar '{}': {}", caminho, e))?;
        #[cfg(unix)]
        {
            use std::fs::Permissions;
            use std::os::unix::fs::PermissionsExt;
            let mut permissao = fs::metadata(caminho)
                .map_err(|e| e.to_string())?
                .permissions();
            permissao.set_mode(0o755);
            fs::set_permissions(caminho, permissao).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Escreve o ELF64 Linux em `caminho` com permissão de execução (0755).
    /// Mantido para compatibilidade; use `gravar_nativo(FormatoObjeto::Elf64, ...)`.
    pub fn gravar_elf64(&self, caminho: &str, entrada: &str) -> Result<(), String> {
        self.gravar_nativo(FormatoObjeto::Elf64, caminho, entrada)
    }
}

/// Adiciona `nome` ao final de `strtab` e retorna o offset.
pub(crate) fn adicionar_nome_strtab(strtab: &mut Vec<u8>, nome: &str) -> u32 {
    let off = strtab.len() as u32;
    strtab.extend_from_slice(nome.as_bytes());
    strtab.push(0);
    off
}

/// Escreve um símbolo ELF (24 bytes) em `dst`.
pub(crate) fn escrever_simbolo(
    dst: &mut Vec<u8>,
    st_name: u32,
    st_info: u8,
    st_other: u8,
    st_shndx: u16,
    st_value: u64,
    st_size: u64,
) {
    dst.extend_from_slice(&st_name.to_le_bytes());
    dst.push(st_info);
    dst.push(st_other);
    dst.extend_from_slice(&st_shndx.to_le_bytes());
    dst.extend_from_slice(&st_value.to_le_bytes());
    dst.extend_from_slice(&st_size.to_le_bytes());
}

/// Escreve `data` em `dst` começando em `offset`.
pub(crate) fn escrever_em(dst: &mut [u8], offset: usize, data: &[u8]) {
    if data.is_empty() {
        return;
    }
    dst[offset..offset + data.len()].copy_from_slice(data);
}

impl Default for NativeCodegen {
    fn default() -> Self {
        Self::novo()
    }
}
