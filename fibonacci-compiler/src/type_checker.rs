//! Verificador de tipos da linguagem fibonacci.
//! Percorre o AST e garante que todas as operações respeitem as regras de tipo
//! definidas na Etapa 2 (tipagem estática com inferência local).

use crate::ast::*;
use crate::builtins::{self, RetornoBuiltin};

/// Erro de tipo com contexto.
#[derive(Debug)]
pub struct ErroTipo {
    pub mensagem: String,
}

impl ErroTipo {
    fn novo(mensagem: &str) -> Self {
        Self { mensagem: mensagem.to_string() }
    }
}

impl std::fmt::Display for ErroTipo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.mensagem)
    }
}

/// Ambiente de tipos: associa nomes a seus tipos.
#[derive(Debug, Clone)]
struct ContextoTipos {
    variaveis: Vec<std::collections::HashMap<String, Tipo>>,
    /// Rastreamento de handles de isolate (v0.25.0 — join tipado): variável
    /// → função alvo do `spawn` que a produziu. Pilha paralela à de
    /// `variaveis` (mesmos escopos) — `join(h)` resolve o tipo de retorno do
    /// alvo quando `h` é um handle rastreado.
    isolates: Vec<std::collections::HashMap<String, String>>,
    funcoes: std::collections::HashMap<String, (Vec<Tipo>, Tipo)>,
    /// Funções externas cuja assinatura termina em `...`.
    funcoes_variadicas: std::collections::HashSet<String>,
    structs: std::collections::HashMap<String, Vec<(String, Tipo)>>,
    enums: std::collections::HashMap<String, Vec<VariacaoEnum>>,
    traits: std::collections::HashMap<String, Vec<AssinaturaMetodo>>,
    /// Tabela de impls: tipo -> método -> (nº de argumentos sem `self`, retorno).
    impls: std::collections::HashMap<String, std::collections::HashMap<String, (usize, Tipo)>>,
}

impl ContextoTipos {
    fn novo() -> Self {
        let mut funcoes = std::collections::HashMap::new();
        let mut variaveis = std::collections::HashMap::new();
        // Funções built-in: tabela genérica (builtins.rs) — fonte única
        // de verdade compartilhada com o compilador e a VM.
        for b in builtins::todos() {
            let retorno = b.tipo_referencia();
            funcoes.insert(b.nome.to_string(), (b.parametros.clone(), retorno.clone()));
            variaveis.insert(
                b.nome.to_string(),
                Tipo::Funcao(b.parametros.clone(), Box::new(retorno)),
            );
        }

        Self {
            variaveis: vec![variaveis],
            isolates: vec![std::collections::HashMap::new()],
            funcoes,
            funcoes_variadicas: std::collections::HashSet::new(),
            structs: std::collections::HashMap::new(),
            enums: std::collections::HashMap::new(),
            traits: std::collections::HashMap::new(),
            impls: std::collections::HashMap::new(),
        }
    }

    fn escopo_novo(&mut self) {
        self.variaveis.push(std::collections::HashMap::new());
        self.isolates.push(std::collections::HashMap::new());
    }

    fn escopo_sair(&mut self) {
        if self.variaveis.len() > 1 {
            self.variaveis.pop();
            self.isolates.pop();
        }
    }

    fn definir_variavel(&mut self, nome: &str, tipo: Tipo) {
        if let Some(escopo) = self.variaveis.last_mut() {
            escopo.insert(nome.to_string(), tipo);
        }
    }

    fn buscar_variavel(&self, nome: &str) -> Option<Tipo> {
        for escopo in self.variaveis.iter().rev() {
            if let Some(t) = escopo.get(nome) {
                return Some(t.clone());
            }
        }
        None
    }

    /// Registra `nome` como handle do isolate criado por `spawn alvo(...)`
    /// (v0.25.0 — join tipado).
    fn definir_isolate(&mut self, nome: &str, alvo: &str) {
        if let Some(escopo) = self.isolates.last_mut() {
            escopo.insert(nome.to_string(), alvo.to_string());
        }
    }

    /// Função alvo de um handle rastreado (varredura dos escopos, como
    /// `buscar_variavel`).
    fn buscar_isolate(&self, nome: &str) -> Option<String> {
        for escopo in self.isolates.iter().rev() {
            if let Some(alvo) = escopo.get(nome) {
                return Some(alvo.clone());
            }
        }
        None
    }
}

/// Verificador principal.
pub struct TypeChecker {
    contexto: ContextoTipos,
    funcao_atual_retorno: Tipo,
    /// Rigidez de retorno durante a inferência de closures sem anotação
    /// (v0.28.0): `Some(C)` faz o `return expr` EXIGIR tipo compatível com
    /// C — sem isso o primeiro candidato sempre passaria. Isolado em
    /// closures aninhadas (o braço Fechamento zera e restaura).
    rigor_retorno: Option<Tipo>,
}

impl TypeChecker {
    pub fn novo() -> Self {
        Self {
            contexto: ContextoTipos::novo(),
            funcao_atual_retorno: Tipo::Primitivo(TipoPrimitivo::Unidade),
            rigor_retorno: None,
        }
    }

    /// Verifica todas as declarações de nível superior.
    pub fn verificar(&mut self, declaracoes: &[Declaracao]) -> Result<(), ErroTipo> {
        // Primeira passagem: registrar assinaturas de funções, structs, enums e traits
        for decl in declaracoes {
            self.registrar_assinatura(decl)?;
        }

        // Segunda passagem: verificar corpos
        for decl in declaracoes {
            self.verificar_declaracao(decl)?;
        }

        Ok(())
    }

    fn registrar_assinatura(&mut self, decl: &Declaracao) -> Result<(), ErroTipo> {
        match decl {
            Declaracao::Funcao { nome, parametros_tipo, parametros, retorno, .. } => {
                // Converter tipos Nomeado que são parâmetros genéricos para Tipo::Generico
                let genericos: std::collections::HashSet<String> = parametros_tipo
                    .iter()
                    .map(|(n, _)| n.clone())
                    .collect();
                let tipos_param: Vec<Tipo> = parametros.iter().map(|(_, t)| {
                    if let Tipo::Nomeado(ref n) = t {
                        if genericos.contains(n) {
                            return Tipo::Generico(n.clone());
                        }
                    }
                    t.clone()
                }).collect();
                let tipo_ret = retorno.clone().unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
                self.contexto.funcoes.insert(
                    nome.clone(),
                    (tipos_param, tipo_ret),
                );
                Ok(())
            }
            Declaracao::Estrutura { nome, campos, .. } => {
                self.contexto.structs.insert(nome.clone(), campos.clone());
                Ok(())
            }
            Declaracao::Enumeracao { nome, variacoes, .. } => {
                self.contexto.enums.insert(nome.clone(), variacoes.clone());
                Ok(())
            }
            Declaracao::Trait { nome, metodos, .. } => {
                self.contexto.traits.insert(nome.clone(), metodos.clone());
                Ok(())
            }
            Declaracao::FuncaoExterna { nome, parametros, retorno, variadica, .. } => {
                let tipos_param: Vec<Tipo> = parametros.iter().map(|(_, t)| t.clone()).collect();
                let tipo_ret = retorno.clone().unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
                self.contexto.funcoes.insert(
                    nome.clone(),
                    (tipos_param, tipo_ret),
                );
                if *variadica {
                    self.contexto.funcoes_variadicas.insert(nome.clone());
                }
                Ok(())
            }
            Declaracao::Impl { tipo_alvo, para_tipo, metodos } => {
                // Registra os métodos para verificação de chamadas
                // `obj.metodo(args)` (o dispatch em runtime usa a tabela
                // equivalente no chunk, construída pelo compiler).
                let entrada = self.contexto.impls.entry(tipo_alvo.clone()).or_default();
                for m in metodos {
                    // Aridade sem o parâmetro `self`.
                    let n_args = m.parametros.iter().filter(|(n, _)| n != "self").count();
                    let retorno = m.retorno.clone()
                        .unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
                    entrada.insert(m.nome.clone(), (n_args, retorno));
                }
                // `impl Trait for Tipo`: todos os métodos da trait devem existir.
                if let Some(trait_nome) = para_tipo {
                    if let Some(assinaturas) = self.contexto.traits.get(trait_nome) {
                        for ass in assinaturas {
                            if !metodos.iter().any(|m| m.nome == ass.nome) {
                                return Err(ErroTipo::novo(&format!(
                                    "impl para '{}': método '{}' da trait '{}' não implementado",
                                    tipo_alvo, ass.nome, trait_nome
                                )));
                            }
                        }
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn verificar_declaracao(&mut self, decl: &Declaracao) -> Result<(), ErroTipo> {
        match decl {
            Declaracao::VariavelGlobal { nome, tipo, valor, .. } => {
                let tipo_valor = self.verificar_expressao(valor)?;
                if !tipos_compatíveis(tipo, &tipo_valor) {
                    return Err(ErroTipo::novo(&format!(
                        "Variável global '{}' declarada como {:?}, mas recebido {:?}",
                        nome, tipo, tipo_valor
                    )));
                }
                self.contexto.definir_variavel(nome, tipo.clone());
                Ok(())
            }
            Declaracao::Constante { nome, tipo, valor, .. } => {
                let tipo_valor = self.verificar_expressao(valor)?;
                if !tipos_compatíveis(tipo, &tipo_valor) {
                    return Err(ErroTipo::novo(&format!(
                        "Constante '{}' declarada como {:?}, mas recebido {:?}",
                        nome, tipo, tipo_valor
                    )));
                }
                self.contexto.definir_variavel(nome, tipo.clone());
                Ok(())
            }
            Declaracao::Funcao { nome, parametros, retorno, corpo, .. } => {
                let tipo_ret = retorno.clone().unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
                self.funcao_atual_retorno = tipo_ret.clone();

                self.contexto.escopo_novo();
                for (nome_param, tipo_param) in parametros {
                    self.contexto.definir_variavel(nome_param, tipo_param.clone());
                }
                self.verificar_bloco(corpo)?;
                self.contexto.escopo_sair();

                Ok(())
            }
            Declaracao::Estrutura { .. } | Declaracao::Enumeracao { .. } |
            Declaracao::TipoAlias { .. } | Declaracao::Trait { .. } |
            Declaracao::Impl { .. } | Declaracao::Importacao { .. } | Declaracao::FuncaoExterna { .. } => {
                // Estruturas já registradas; corpos de impl são verificados aqui
                match decl {
                    Declaracao::Impl { tipo_alvo, metodos, .. } => {
                        for m in metodos {
                            self.verificar_metodo_impl(m, tipo_alvo)?;
                        }
                        Ok(())
                    }
                    _ => Ok(()),
                }
            }
        }
    }

    /// Verifica o corpo de um método de `impl`, tipando `self` como o tipo
    /// alvo da implementação (ex.: `impl Desenhavel for Quadrado` → `self: Quadrado`).
    fn verificar_metodo_impl(&mut self, fn_decl: &DeclFuncao, tipo_alvo: &str) -> Result<(), ErroTipo> {
        self.contexto.escopo_novo();
        for (nome_param, tipo_param) in &fn_decl.parametros {
            if nome_param == "self" {
                self.contexto.definir_variavel(
                    nome_param,
                    Tipo::Nomeado(tipo_alvo.to_string()),
                );
            } else {
                self.contexto.definir_variavel(nome_param, tipo_param.clone());
            }
        }
        self.verificar_bloco(&fn_decl.corpo)?;
        self.contexto.escopo_sair();
        Ok(())
    }

    fn verificar_funcao_interna(&mut self, fn_decl: &DeclFuncao) -> Result<(), ErroTipo> {
        self.contexto.escopo_novo();
        for (nome_param, tipo_param) in &fn_decl.parametros {
            self.contexto.definir_variavel(nome_param, tipo_param.clone());
        }
        self.verificar_bloco(&fn_decl.corpo)?;
        self.contexto.escopo_sair();
        Ok(())
    }

    fn verificar_bloco(&mut self, bloco: &Bloco) -> Result<(), ErroTipo> {
        self.contexto.escopo_novo();
        for comando in &bloco.comandos {
            self.verificar_comando(comando)?;
        }
        self.contexto.escopo_sair();
        Ok(())
    }

    fn verificar_comando(&mut self, comando: &Comando) -> Result<(), ErroTipo> {
        match comando {
            Comando::DeclaracaoLocal { mutavel: _, nome, tipo, valor } => {
                // v0.27.0: recursão via closure (pré-registro do alvo).
                // v0.28.0: inferência de retorno sem anotação (pontos fixos)
                // — sem ela a autochamada recursiva tipa Unit e a aritmética
                // falha; com ela a closure ganha o tipo concreto.
                let inferido = self.inferir_retorno_fechamento(nome, valor);
                if inferido.is_none() {
                    self.pre_registrar_fechamento(nome, valor);
                }
                let tipo_inferido = match inferido {
                    Some(t) => t,
                    None => self.verificar_expressao(valor)?,
                };
                let tipo_final = match tipo {
                    Some(t) => {
                        if !tipos_compatíveis(t, &tipo_inferido) {
                            return Err(ErroTipo::novo(&format!(
                                "Variável '{}' declarada como {:?}, mas expressão é {:?}",
                                nome, t, tipo_inferido
                            )));
                        }
                        t.clone()
                    }
                    None => tipo_inferido,
                };
                self.contexto.definir_variavel(nome, tipo_final);
                // v0.25.0: rastreamento de handle de isolate (join tipado).
                self.rastrear_isolate(nome, valor);
                Ok(())
            }
            Comando::Expressao(expressao) => {
                self.verificar_expressao(expressao)?;
                Ok(())
            }
            Comando::While { condicao, corpo } => {
                let tipo_condicao = self.verificar_expressao(condicao)?;
                if !matches!(tipo_condicao, Tipo::Primitivo(TipoPrimitivo::Bool)) {
                    return Err(ErroTipo::novo(&format!(
                        "Condição do 'while' deve ser booleana, found {:?}",
                        tipo_condicao
                    )));
                }
                self.verificar_bloco(corpo)?;
                Ok(())
            }
            Comando::Loop { corpo } => {
                self.verificar_bloco(corpo)?;
                Ok(())
            }
            Comando::Quebra | Comando::Continuar => Ok(()),
        }
    }

    /// Registra o rastreamento de handle de isolate de uma variável
    /// (v0.25.0 — join tipado): `spawn f(...)` liga a variável ao alvo `f`;
    /// a atribuição/declaração a partir de outro handle rastreado propaga.
    /// Outros valores não alteram o rastreamento (caso patológico — handle
    /// sobrescrito com valor não handle — mantém o último alvo).
    fn rastrear_isolate(&mut self, nome: &str, valor: &Expressao) {
        match valor {
            Expressao::Spawn { nome: alvo, .. } => {
                self.contexto.definir_isolate(nome, alvo);
            }
            Expressao::Identificador(v) => {
                if let Some(alvo) = self.contexto.buscar_isolate(v) {
                    self.contexto.definir_isolate(nome, &alvo);
                }
            }
            _ => {}
        }
    }

    /// v0.28.0: infere o retorno de closure SEM anotação cujo corpo tem
    /// `return expr` — pontos fixos por candidato: o primeiro tipo que faz o
    /// corpo passar (com a rigidez de retorno ligada) vence. Sem a rigidez o
    /// primeiro candidato sempre passaria (o `return` não é conferido fora
    /// dela). A autochamada da recursão ganha o tipo do candidato
    /// (pré-registrado a cada tentativa). `None` = nenhum candidato funcionou
    /// (o chamador segue no fluxo normal). Ordem dos candidatos: inteiros →
    /// float → bool → char → string (a primeira que fecha vence — corpos
    /// misturos são ambíguos por natureza; anote o tipo).
    fn inferir_retorno_fechamento(
        &mut self,
        nome: &str,
        valor: &Expressao,
    ) -> Option<Tipo> {
        let (parametros, corpo) = match valor {
            Expressao::Fechamento { parametros, retorno: None, corpo, .. } => {
                (parametros, corpo)
            }
            _ => return None,
        };
        let mut returns: Vec<&Expressao> = Vec::new();
        crate::capturas::coletar_returns_valor(corpo, &mut returns);
        if returns.is_empty() {
            return None;
        }
        let tipos_param: Vec<Tipo> =
            parametros.iter().map(|(_, t)| t.clone()).collect();
        let candidatos = [
            TipoPrimitivo::I32,
            TipoPrimitivo::I64,
            TipoPrimitivo::F64,
            TipoPrimitivo::Bool,
            TipoPrimitivo::Char,
            TipoPrimitivo::String,
        ];
        for cand in candidatos {
            self.rigor_retorno = Some(Tipo::Primitivo(cand.clone()));
            self.contexto.definir_variavel(
                nome,
                Tipo::Funcao(tipos_param.clone(), Box::new(Tipo::Primitivo(cand.clone()))),
            );
            if self.verificar_expressao(valor).is_ok() {
                self.rigor_retorno = None;
                return Some(Tipo::Funcao(tipos_param, Box::new(Tipo::Primitivo(cand))));
            }
        }
        self.rigor_retorno = None;
        None
    }

    /// v0.27.0: recursão via closure — pré-registra a variável que recebe um
    /// literal de closure com o tipo da closure ANTES de verificar o corpo
    /// (a autorreferência `let f = fn(x): i32 { ... f(x-1) ... }` precisa de
    /// `f` no escopo). Recursão exige tipo de retorno anotado: sem anotação o
    /// tipo pré-registrado é Unit e aritmética sobre a autochamada falha.
    fn pre_registrar_fechamento(&mut self, nome: &str, valor: &Expressao) {
        if let Expressao::Fechamento { parametros, retorno, .. } = valor {
            let tipos_param: Vec<Tipo> =
                parametros.iter().map(|(_, t)| t.clone()).collect();
            let tipo_ret = retorno
                .clone()
                .map(|t| *t)
                .unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
            self.contexto
                .definir_variavel(nome, Tipo::Funcao(tipos_param, Box::new(tipo_ret)));
        }
    }

    /// v0.25.0: tipo de retorno do alvo do spawn para `join(arg)` — o handle
    /// rastreado (identificador ligado a `spawn f(...)`) ou a própria
    /// expressão `spawn f(...)` resolvem para o retorno de `f`; qualquer
    /// outro caso é `None` (o chamador cai no tipo dinâmico do built-in).
    fn tipo_do_target_join(&self, arg: &Expressao) -> Option<Tipo> {
        let alvo = match arg {
            Expressao::Spawn { nome, .. } => Some(nome.clone()),
            Expressao::Identificador(v) => self.contexto.buscar_isolate(v),
            _ => None,
        }?;
        self.contexto.funcoes.get(&alvo).map(|(_, r)| r.clone())
    }

    /// Verifica uma expressão e retorna seu tipo.
    fn verificar_expressao(&mut self, expr: &Expressao) -> Result<Tipo, ErroTipo> {
        match expr {
            Expressao::Literal(lit) => Ok(tipo_do_literal(lit)),
            Expressao::Identificador(nome) => {
                if let Some(t) = self.contexto.buscar_variavel(nome) {
                    Ok(t)
                } else if let Some((parametros, retorno)) = self.contexto.funcoes.get(nome) {
                    Ok(Tipo::Funcao(parametros.clone(), Box::new(retorno.clone())))
                } else {
                    Err(ErroTipo::novo(&format!("Variável ou função '{}' não declarada", nome)))
                }
            }
            Expressao::Metodo { objeto, metodo, argumentos } => {
                // Chamada de método `obj.metodo(args)`: verificada na tabela
                // de impls (tipo -> método -> aridade/retorno). O dispatch em
                // runtime usa a mesma chave "Tipo.metodo" no chunk.
                let t_obj = self.verificar_expressao(objeto)?;
                for arg in argumentos {
                    self.verificar_expressao(arg)?;
                }
                match t_obj {
                    Tipo::Nomeado(tipo) => {
                        if let Some((n_args, retorno)) = self
                            .contexto
                            .impls
                            .get(&tipo)
                            .and_then(|ms| ms.get(metodo.as_str()))
                            .cloned()
                        {
                            if argumentos.len() != n_args {
                                return Err(ErroTipo::novo(&format!(
                                    "Método '{}.{}': esperado {} argumento(s), recebido {}",
                                    tipo,
                                    metodo,
                                    n_args,
                                    argumentos.len()
                                )));
                            }
                            return Ok(retorno);
                        }
                        // v0.28.0: campo closure — `p.f()` onde `f: fn(...)`
                        // é CAMPO do struct: chama a closure diretamente (a VM
                        // despacha o campo em runtime; o nativo carrega o
                        // campo + chamada indireta). Sem `self`.
                        if let Some(campos) = self.contexto.structs.get(&tipo) {
                            if let Some((_, Tipo::Funcao(parametros_f, ret_f))) =
                                campos.iter().find(|(c, _)| c == metodo)
                            {
                                if argumentos.len() != parametros_f.len() {
                                    return Err(ErroTipo::novo(&format!(
                                        "closure '{}.{}': esperado {} argumento(s), recebido {}",
                                        tipo,
                                        metodo,
                                        parametros_f.len(),
                                        argumentos.len()
                                    )));
                                }
                                return Ok((**ret_f).clone());
                            }
                        }
                        Err(ErroTipo::novo(&format!(
                            "Método '{}' não implementado para '{}'",
                            metodo, tipo
                        )))
                    }
                    _ => Err(ErroTipo::novo(&format!(
                        "Chamada de método '.{}' em valor sem tipo nomeado",
                        metodo
                    ))),
                }
            }
            Expressao::Chamada { funcao, argumentos } => {
                // Funções built-in (tabela genérica em builtins.rs):
                // aceitam qualquer tipo nos argumentos (comportamento
                // legado). `array_empurrar` (RetornoBuiltin::PrimeiroArg)
                // impõe a aridade e retorna o tipo do array (1º argumento).
                if let Expressao::Identificador(nome) = funcao.as_ref() {
                    if let Some(b) = builtins::buscar(nome) {
                        if let RetornoBuiltin::PrimeiroArg { .. } = b.retorno {
                            if argumentos.len() != b.aridade {
                                return Err(ErroTipo::novo(&format!(
                                    "{} espera {} argumentos (array, item)",
                                    b.nome, b.aridade
                                )));
                            }
                            let tipo_array = self.verificar_expressao(&argumentos[0])?;
                            let _tipo_item = self.verificar_expressao(&argumentos[1])?;
                            return Ok(tipo_array);
                        }
                        // v0.25.0: join tipado — `join(h)` ganha o tipo de
                        // retorno do alvo do spawn (handle rastreado: o
                        // identificador ligado a `spawn f(...)` ou o próprio
                        // `join(spawn f())`). Não rastreado cai no tipo
                        // dinâmico da tabela (aritmética exige tipo concreto).
                        if b.nome == "join" && argumentos.len() == 1 {
                            let tipo_join = self.tipo_do_target_join(&argumentos[0]);
                            self.verificar_expressao(&argumentos[0])?;
                            return Ok(tipo_join.unwrap_or_else(|| b.tipo_referencia()));
                        }
                        for arg in argumentos {
                            self.verificar_expressao(arg)?;
                        }
                        // canal_novo cria um canal dinâmico (Canal(Unidade)),
                        // compatível com qualquer Chan<T> declarado (legado).
                        return Ok(b.tipo_referencia());
                    }
                }

                let tipo_funcao = self.verificar_expressao(funcao)?;
                match tipo_funcao {
                    Tipo::Funcao(parametros, retorno) => {
                        let variadica = match funcao.as_ref() {
                            Expressao::Identificador(nome) => {
                                self.contexto.funcoes_variadicas.contains(nome)
                            }
                            _ => false,
                        };
                        let aridade_ok = if variadica {
                            argumentos.len() >= parametros.len()
                        } else {
                            argumentos.len() == parametros.len()
                        };
                        if !aridade_ok {
                            return Err(ErroTipo::novo(
                                "Número incorreto de argumentos na chamada de função",
                            ));
                        }
                        for (indice, argumento) in argumentos.iter().enumerate() {
                            let tipo_arg = self.verificar_expressao(argumento)?;
                            if let Some(tipo_esp) = parametros.get(indice) {
                                if !tipos_compatíveis(&tipo_arg, tipo_esp) {
                                    return Err(ErroTipo::novo(
                                        &format!("Argumento incompatível: esperado {:?}, recebido {:?}", tipo_esp, tipo_arg),
                                    ));
                                }
                            }
                        }
                        Ok(*retorno)
                    }
                    _ => Err(ErroTipo::novo("Tentativa de chamar um valor que não é função")),
                }
            }
            Expressao::Binario { esquerda, operador, direita } => {
                let t_esq = self.verificar_expressao(esquerda)?;
                let t_dir = self.verificar_expressao(direita)?;

                match operador {
                    OperadorBinario::Mais | OperadorBinario::Menos |
                    OperadorBinario::Vezes | OperadorBinario::Divisao | OperadorBinario::Modulo => {
                        // Concatenação: `string + anything` resulta em string
                        // (a VM converte o outro lado; caracteres e números são aceitos).
                        if matches!(operador, OperadorBinario::Mais)
                            && (matches!(t_esq, Tipo::Primitivo(TipoPrimitivo::String))
                                || matches!(t_dir, Tipo::Primitivo(TipoPrimitivo::String)))
                        {
                            return Ok(Tipo::Primitivo(TipoPrimitivo::String));
                        }
                        if !eh_numerico(&t_esq) || !eh_numerico(&t_dir) {
                            return Err(ErroTipo::novo("Operadores aritméticos exigem tipos numéricos"));
                        }
                        // Promoção de tipo: se um dos operandos é float,
                        // o resultado é float (f64 na VM).
                        if eh_float(&t_esq) || eh_float(&t_dir) {
                            Ok(Tipo::Primitivo(TipoPrimitivo::F64))
                        } else if t_esq != t_dir {
                            // Inteiros de larguras diferentes: promove para i64.
                            Ok(Tipo::Primitivo(TipoPrimitivo::I64))
                        } else {
                            Ok(t_esq)
                        }
                    }
                    OperadorBinario::Igual | OperadorBinario::Diferente => {
                        if !eh_numerico(&t_esq) || !eh_numerico(&t_dir) {
                            if t_esq != t_dir {
                                return Err(ErroTipo::novo("Operadores de igualdade exigem operandos do mesmo tipo"));
                            }
                        }
                        Ok(Tipo::Primitivo(TipoPrimitivo::Bool))
                    }
                    OperadorBinario::Menor | OperadorBinario::Maior |
                    OperadorBinario::MenorIgual | OperadorBinario::MaiorIgual => {
                        if !eh_numerico(&t_esq) || !eh_numerico(&t_dir) {
                            return Err(ErroTipo::novo("Operadores relacionais exigem tipos numéricos"));
                        }
                        Ok(Tipo::Primitivo(TipoPrimitivo::Bool))
                    }
                    OperadorBinario::E | OperadorBinario::Ou => {
                        if t_esq != Tipo::Primitivo(TipoPrimitivo::Bool) ||
                           t_dir != Tipo::Primitivo(TipoPrimitivo::Bool) {
                            return Err(ErroTipo::novo("Operadores lógicos exigem operandos booleanos"));
                        }
                        Ok(Tipo::Primitivo(TipoPrimitivo::Bool))
                    }
                }
            }
            Expressao::Unario { operador, operando } => {
                let t = self.verificar_expressao(operando)?;
                match operador {
                    OperadorUnario::Nao => {
                        if t != Tipo::Primitivo(TipoPrimitivo::Bool) {
                            return Err(ErroTipo::novo("Operador '!' exige booleano"));
                        }
                        Ok(Tipo::Primitivo(TipoPrimitivo::Bool))
                    }
                    OperadorUnario::Menos | OperadorUnario::Mais => {
                        if !eh_numerico(&t) {
                            return Err(ErroTipo::novo("Operador unário '-' exige numérico"));
                        }
                        Ok(t)
                    }
                    _ => Ok(t),
                }
            }
            Expressao::If { condicao, entao, senao } => {
                let t_cond = self.verificar_expressao(condicao)?;
                if t_cond != Tipo::Primitivo(TipoPrimitivo::Bool) {
                    return Err(ErroTipo::novo("Condição de 'if' deve ser booleana"));
                }
                let t_entao = self.verificar_bloco_como_expressao(entao)?;
                let t_senao = match senao {
                    Some(b) => self.verificar_bloco_como_expressao(b)?,
                    None => Tipo::Primitivo(TipoPrimitivo::Unidade),
                };
                if t_entao != t_senao {
                    return Err(ErroTipo::novo("Ramos de 'if' devem retornar o mesmo tipo"));
                }
                Ok(t_entao)
            }
            Expressao::Match { expressao, ramos } => {
                let t_expr = self.verificar_expressao(expressao)?;
                let mut tipo_ramo: Option<Tipo> = None;
                for ramo in ramos {
                    self.verificar_pattern(&ramo.padrao, &t_expr)?;
                    let t_corpo = self.verificar_expressao(&ramo.corpo)?;
                    match &tipo_ramo {
                        None => tipo_ramo = Some(t_corpo),
                        Some(t) if *t != t_corpo => {
                            return Err(ErroTipo::novo("Todos os ramos de 'match' devem retornar o mesmo tipo"));
                        }
                        Some(_) => {}
                    }
                }
                Ok(tipo_ramo.unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade)))
            }
            Expressao::Try { bloco, tratamentos, senao } => {
                let t_bloco = self.verificar_bloco_como_expressao(bloco)?;
                // Em uma linguagem completa, extrairíamos T de Result<T, E> aqui.
                // Neste esqueleto, assumimos que o tipo do bloco é o tipo de sucesso.
                let mut tipos_tratamentos = Vec::new();
                for (padrao, corpo) in tratamentos {
                    self.verificar_pattern(padrao, &t_bloco)?;
                    // Se o padrão é um identificador, vincular a variável no escopo do
                    // handler. A mensagem de erro empilhada pela VM é do tipo string.
                    if let Pattern::Identificador(nome) = padrao {
                        self.contexto.definir_variavel(
                            nome.as_str(),
                            Tipo::Primitivo(TipoPrimitivo::String),
                        );
                    }
                    tipos_tratamentos.push(self.verificar_bloco_como_expressao(corpo)?);
                    // Remove a variável do escopo após o handler.
                    if let Pattern::Identificador(nome) = padrao {
                        // Simplificado: não removemos, mas em implementação completa deveria ser escopo aninhado.
                        let _ = nome;
                    }
                }
                let t_senao = match senao {
                    Some(b) => self.verificar_bloco_como_expressao(b)?,
                    None => t_bloco.clone(),
                };
                // Verifica que tratamentos e else são compatíveis com o tipo do bloco
                for t in &tipos_tratamentos {
                    if *t != t_bloco {
                        return Err(ErroTipo::novo("Tratamentos de 'try' devem retornar o mesmo tipo do bloco"));
                    }
                }
                if t_senao != t_bloco {
                    return Err(ErroTipo::novo("O bloco 'else' de 'try' deve retornar o mesmo tipo do bloco"));
                }
                Ok(t_bloco)
            }
            Expressao::Bloco(bloco) => self.verificar_bloco_como_expressao(bloco),
            Expressao::Atribuicao { alvo, valor } => {
                let tipo_var = self.contexto.buscar_variavel(alvo)
                    .ok_or_else(|| ErroTipo::novo(&format!("Variável '{}' não declarada", alvo)))?;
                // v0.27.0: recursão via closure (pré-registro; a comparação
                // acima usa o tipo ANTIGO da variável).
                self.pre_registrar_fechamento(alvo, valor);
                let tipo_valor = self.verificar_expressao(valor)?;
                if tipo_var != tipo_valor {
                    return Err(ErroTipo::novo(&format!(
                        "Atribuição incompatível: '{}' é {:?}, expressão é {:?}", alvo, tipo_var, tipo_valor
                    )));
                }
                // v0.25.0: `h = spawn f()` re-rastreia o handle (join tipado).
                self.rastrear_isolate(alvo, valor);
                Ok(tipo_var)
            }
            Expressao::AtribuicaoComposta { alvo, operador, valor } => {
                let tipo_var = self.contexto.buscar_variavel(alvo)
                    .ok_or_else(|| ErroTipo::novo(&format!("Variável '{}' não declarada", alvo)))?;
                let tipo_valor = self.verificar_expressao(valor)?;
                if tipo_var != tipo_valor {
                    return Err(ErroTipo::novo(&format!(
                        "Atribuição composta incompatível em '{}'", alvo
                    )));
                }
                Ok(tipo_var)
            }
            Expressao::ConstrucaoEstrutura { nome, campos } => {
                let campos_estrutura = self.contexto.structs.get(nome)
                    .ok_or_else(|| ErroTipo::novo(&format!("Estrutura '{}' não declarada", nome)))?
                    .clone();
                if campos.len() != campos_estrutura.len() {
                    return Err(ErroTipo::novo("Número incorreto de campos na construção de struct"));
                }
                for ((nome_campo, valor), (nome_est, tipo_est)) in campos.iter().zip(campos_estrutura.iter()) {
                    if nome_campo != nome_est {
                        return Err(ErroTipo::novo(&format!("Campo '{}' não existe em '{}'", nome_campo, nome)));
                    }
                    let tipo_valor = self.verificar_expressao(valor)?;
                    if tipo_valor != *tipo_est {
                        return Err(ErroTipo::novo(&format!(
                            "Campo '{}' esperado {:?}, recebido {:?}", nome_campo, tipo_est, tipo_valor
                        )));
                    }
                }
                Ok(Tipo::Nomeado(nome.clone()))
            }
            Expressao::ConstrucaoArray { elementos } => {
                if elementos.is_empty() {
                    return Err(ErroTipo::novo("Array vazio não possui tipo inferível"));
                }
                let tipo_elem = self.verificar_expressao(&elementos[0])?;
                for elem in &elementos[1..] {
                    let t = self.verificar_expressao(elem)?;
                    if t != tipo_elem {
                        return Err(ErroTipo::novo("Todos os elementos de um array devem ter o mesmo tipo"));
                    }
                }
                Ok(Tipo::Vetor(Box::new(tipo_elem)))
            }
            Expressao::Campo { objeto, campo } => {
                let t_obj = self.verificar_expressao(objeto)?;
                match t_obj {
                    Tipo::Nomeado(nome) => {
                        let campos = self.contexto.structs.get(&nome)
                            .ok_or_else(|| ErroTipo::novo(&format!("Estrutura '{}' não declarada", nome)))?;
                        for (nome_campo, tipo_campo) in campos {
                            if nome_campo == campo {
                                return Ok(tipo_campo.clone());
                            }
                        }
                        Err(ErroTipo::novo(&format!("Campo '{}' não existe em '{}'", campo, nome)))
                    }
                    _ => Err(ErroTipo::novo("Acesso a campo em tipo não estruturado")),
                }
            }
            Expressao::Indexacao { objeto, indice } => {
                let t_obj = self.verificar_expressao(objeto)?;
                let t_indice = self.verificar_expressao(indice)?;
                if t_indice != Tipo::Primitivo(TipoPrimitivo::I32) &&
                   t_indice != Tipo::Primitivo(TipoPrimitivo::I64) &&
                   t_indice != Tipo::Primitivo(TipoPrimitivo::U32) &&
                   t_indice != Tipo::Primitivo(TipoPrimitivo::U64) {
                    return Err(ErroTipo::novo("Índice de array deve ser inteiro"));
                }
                match t_obj {
                    Tipo::Vetor(t) => Ok(*t),
                    Tipo::Array { elemento, .. } => Ok(*elemento),
                    _ => Err(ErroTipo::novo("Indexação apenas em arrays e vetores")),
                }
            }
            Expressao::PropagarErro(inner) => {
                // `?` sobre um valor: o tipo é o do próprio valor.
                // Em runtime, Nulo vira um erro capturável por try/handle.
                self.verificar_expressao(inner)
            }
            Expressao::Esperar(inner) => {
                // await expr => tipo da expressão interna.
                // A chamada de uma `async fn` é tipada com o retorno declarado;
                // em runtime o valor é desempacotado pelo Suspender ao retomar.
                self.verificar_expressao(inner)
            }
            Expressao::EnviarCanal(_) | Expressao::ReceberCanal(_) => {
                Ok(Tipo::Primitivo(TipoPrimitivo::Unidade))
            }
            Expressao::Retorno { valor } => {
                if let Some(v) = valor {
                    let t = self.verificar_expressao(v)?;
                    // v0.28.0: rigidez durante a inferência de retorno de
                    // closure sem anotação (pontos fixos por candidato).
                    if let Some(esp) = &self.rigor_retorno {
                        if !tipos_compatíveis(&t, esp) {
                            return Err(ErroTipo::novo(&format!(
                                "return com tipo incompatível com o retorno                                  inferido da closure (esperado {:?}, encontrado {:?})",
                                esp, t
                            )));
                        }
                    }
                }
                // Retorno não produz um valor; o tipo depende do contexto da função
                Ok(Tipo::Primitivo(TipoPrimitivo::Unidade))
            }
            Expressao::Fechamento { parametros, retorno, corpo, .. } => {
                // Lambda (v0.21.0): tipado como função. Closure async
                // (v0.29.0) também: a chamada tipa como o retorno declarado;
                // o `await` desempacota em runtime (mesma convenção da
                // `async fn` nomeada). O corpo é verificado
                // em escopo novo com os parâmetros; o tipo de retorno do
                // lambda sombreia o da função envolvente para `return`s do
                // corpo. Capturas são variáveis locais da função envolvente
                // (sem tipo especial — a captura é por referência em runtime).
                let tipos_param: Vec<Tipo> =
                    parametros.iter().map(|(_, t)| t.clone()).collect();
                let tipo_ret = retorno.clone().map(|t| *t)
                    .unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
                let ret_anterior = self.funcao_atual_retorno.clone();
                self.funcao_atual_retorno = tipo_ret.clone();
                // v0.28.0: closures aninhadas não herdam a rigidez da
                // inferência em curso (cada uma infere o próprio retorno).
                let rigor_salvo = self.rigor_retorno.take();
                self.contexto.escopo_novo();
                for (nome_p, tipo_p) in parametros {
                    self.contexto.definir_variavel(nome_p, tipo_p.clone());
                }
                let resultado = self.verificar_bloco(corpo);
                self.contexto.escopo_sair();
                self.funcao_atual_retorno = ret_anterior;
                self.rigor_retorno = rigor_salvo;
                resultado?;
                Ok(Tipo::Funcao(tipos_param, Box::new(tipo_ret)))
            }
            Expressao::Spawn { nome, argumentos } => {
                // spawn nome(args): roda a função nomeada em um ISOLATE
                // (thread + instância própria de VM) e devolve o identificador
                // do isolate (i64, para join(h)). Argumentos portáveis:
                // escalares, texto, array/struct de portáveis e canais.
                let (params, _retorno) = self
                    .contexto
                    .funcoes
                    .get(nome)
                    .cloned()
                    .ok_or_else(|| {
                        ErroTipo::novo(&format!(
                            "função '{}' não encontrada para spawn",
                            nome
                        ))
                    })?;
                if argumentos.len() != params.len() {
                    return Err(ErroTipo::novo(&format!(
                        "spawn '{}': espera {} argumento(s), recebeu {}",
                        nome,
                        params.len(),
                        argumentos.len()
                    )));
                }
                for arg in argumentos {
                    self.verificar_expressao(arg)?;
                }
                Ok(Tipo::Primitivo(TipoPrimitivo::I64))
            }
            _ => Err(ErroTipo::novo("Expressão não suportada pelo verificador de tipos nesta versão")),
        }
    }

    fn verificar_bloco_como_expressao(&mut self, bloco: &Bloco) -> Result<Tipo, ErroTipo> {
        self.contexto.escopo_novo();
        let mut ultimo_tipo = Tipo::Primitivo(TipoPrimitivo::Unidade);
        for comando in &bloco.comandos {
            match comando {
                Comando::DeclaracaoLocal { nome, tipo, valor, .. } => {
                    // v0.27.0: recursão via closure (pré-registro do alvo).
                    // v0.28.0: inferência de retorno sem anotação.
                    let inferido = self.inferir_retorno_fechamento(nome, valor);
                    if inferido.is_none() {
                        self.pre_registrar_fechamento(nome, valor);
                    }
                    let tipo_inferido = match inferido {
                        Some(t) => t,
                        None => self.verificar_expressao(valor)?,
                    };
                    let tipo_final = match tipo {
                        Some(t) => {
                            if !tipos_compatíveis(t, &tipo_inferido) {
                                return Err(ErroTipo::novo(&format!("Tipo incompatível em declaração local '{}'", nome)));
                            }
                            t.clone()
                        }
                        None => tipo_inferido,
                    };
                    self.contexto.definir_variavel(nome, tipo_final.clone());
                    // v0.25.0: rastreamento de handle de isolate (join tipado).
                    self.rastrear_isolate(nome, valor);
                    ultimo_tipo = tipo_final;
                }
                Comando::Expressao(e) => {
                    ultimo_tipo = self.verificar_expressao(e)?;
                }
                Comando::While { condicao, corpo } => {
                    let tipo_condicao = self.verificar_expressao(condicao)?;
                    if !matches!(tipo_condicao, Tipo::Primitivo(TipoPrimitivo::Bool)) {
                        return Err(ErroTipo::novo(&format!(
                            "Condição do 'while' deve ser booleana, found {:?}",
                            tipo_condicao
                        )));
                    }
                    ultimo_tipo = self.verificar_bloco_como_expressao(corpo)?;
                }
                Comando::Loop { corpo } => {
                    ultimo_tipo = self.verificar_bloco_como_expressao(corpo)?;
                }
                Comando::Quebra | Comando::Continuar => {
                    ultimo_tipo = Tipo::Primitivo(TipoPrimitivo::Unidade);
                }
            }
        }
        self.contexto.escopo_sair();
        Ok(ultimo_tipo)
    }

    fn verificar_pattern(&mut self, padrao: &Pattern, tipo_esperado: &Tipo) -> Result<(), ErroTipo> {
        match padrao {
            Pattern::Curinga => Ok(()),
            Pattern::Identificador(_) => Ok(()),
            Pattern::Literal(lit) => {
                let t_lit = tipo_do_literal(lit);
                if t_lit != *tipo_esperado {
                    return Err(ErroTipo::novo("Padrão literal incompatível com tipo da expressão"));
                }
                Ok(())
            }
            Pattern::ConstrutorEnum { variacao, argumentos, .. } => {
                match tipo_esperado {
                    Tipo::Nomeado(nome) => {
                        let variacoes = self.contexto.enums.get(nome)
                            .ok_or_else(|| ErroTipo::novo(&format!("Enum '{}' não declarada", nome)))?;
                        let variacao_encontrada = variacoes.iter().find(|v| v.nome == *variacao)
                            .ok_or_else(|| ErroTipo::novo(&format!("Variante '{}' não existe em '{}'", variacao, nome)))?;
                        if argumentos.len() != variacao_encontrada.tipos.len() {
                            return Err(ErroTipo::novo("Número incorreto de argumentos no padrão de enum"));
                        }
                        for (arg, tipo_esp) in argumentos.iter().zip(variacao_encontrada.tipos.iter()) {
                            // Simplificado: não verificamos o tipo de cada padrão aninhado profundamente
                            let _ = arg;
                            let _ = tipo_esp;
                        }
                        Ok(())
                    }
                    _ => Err(ErroTipo::novo("Padrão de construtor de enum espera tipo enum")),
                }
            }
            Pattern::Tupla(_) => {
                // Simplificado
                Ok(())
            }
        }
    }
}

/// Verifica se um tipo é numérico.
fn eh_numerico(tipo: &Tipo) -> bool {
    matches!(tipo,
        Tipo::Primitivo(TipoPrimitivo::I8) | Tipo::Primitivo(TipoPrimitivo::I16) |
        Tipo::Primitivo(TipoPrimitivo::I32) | Tipo::Primitivo(TipoPrimitivo::I64) |
        Tipo::Primitivo(TipoPrimitivo::U8) | Tipo::Primitivo(TipoPrimitivo::U16) |
        Tipo::Primitivo(TipoPrimitivo::U32) | Tipo::Primitivo(TipoPrimitivo::U64) |
        Tipo::Primitivo(TipoPrimitivo::F32) | Tipo::Primitivo(TipoPrimitivo::F64)
    )
}

/// Tipo do literal.
fn tipo_do_literal(lit: &Literal) -> Tipo {
    match lit {
        Literal::Inteiro(_) => Tipo::Primitivo(TipoPrimitivo::I32),
        Literal::Flutuante(_) => Tipo::Primitivo(TipoPrimitivo::F64),
        Literal::Caractere(_) => Tipo::Primitivo(TipoPrimitivo::Char),
        Literal::Texto(_) => Tipo::Primitivo(TipoPrimitivo::String),
        Literal::Booleano(_) => Tipo::Primitivo(TipoPrimitivo::Bool),
        Literal::Nulo => Tipo::Primitivo(TipoPrimitivo::Nulo),
    }
}

/// Tipos são compatíveis se forem iguais, com algumas coerções permitidas
/// para interoperabilidade com C (FFI):
/// - `Tipo::Generico` é compatível com qualquer tipo concreto;
/// - tipos inteiros são intercambiáveis entre si (ex.: literal i64 para parâmetro i32);
/// - `String` (texto) é compatível com `*u8`/`*const u8`/`*mut u8` (string C com NUL);
/// - `Null` é compatível com qualquer ponteiro.
fn tipos_compatíveis(a: &Tipo, b: &Tipo) -> bool {
    if a == b {
        return true;
    }
    // Um tipo genérico (parâmetro de tipo) é compatível com qualquer tipo concreto
    if matches!(a, Tipo::Generico(_)) || matches!(b, Tipo::Generico(_)) {
        return true;
    }
    if eh_inteiro(a) && eh_inteiro(b) {
        return true;
    }
    if eh_float(a) && eh_float(b) {
        return true;
    }
    // Texto <-> ponteiro para bytes (string C)
    let texto = matches!(a, Tipo::Primitivo(TipoPrimitivo::String));
    let ptr_texto = matches!(b, Tipo::Ponteiro(ref interno) if ptr_eh_byte(interno));
    if texto && ptr_texto {
        return true;
    }
    let texto_b = matches!(b, Tipo::Primitivo(TipoPrimitivo::String));
    let ptr_texto_a = matches!(a, Tipo::Ponteiro(ref interno) if ptr_eh_byte(interno));
    if texto_b && ptr_texto_a {
        return true;
    }
    // Null -> qualquer ponteiro
    if matches!(a, Tipo::Primitivo(TipoPrimitivo::Nulo)) && matches!(b, Tipo::Ponteiro(_)) {
        return true;
    }
    // Canais: `canal_novo()` cria Canal(Unidade), que é um canal dinâmico —
    // compatível com qualquer Chan<T> declarado.
    if let (Tipo::Canal(ta), Tipo::Canal(tb)) = (a, b) {
        let dyn_a = matches!(**ta, Tipo::Primitivo(TipoPrimitivo::Unidade) | Tipo::Primitivo(TipoPrimitivo::Nulo));
        let dyn_b = matches!(**tb, Tipo::Primitivo(TipoPrimitivo::Unidade) | Tipo::Primitivo(TipoPrimitivo::Nulo));
        if dyn_a || dyn_b {
            return true;
        }
    }
    false
}

fn eh_inteiro(t: &Tipo) -> bool {
    matches!(
        t,
        Tipo::Primitivo(
            TipoPrimitivo::I8 | TipoPrimitivo::I16 | TipoPrimitivo::I32 | TipoPrimitivo::I64 |
            TipoPrimitivo::U8 | TipoPrimitivo::U16 | TipoPrimitivo::U32 | TipoPrimitivo::U64
        )
    )
}

fn eh_float(t: &Tipo) -> bool {
    matches!(t, Tipo::Primitivo(TipoPrimitivo::F32 | TipoPrimitivo::F64))
}

fn ptr_eh_byte(t: &Tipo) -> bool {
    matches!(
        t,
        Tipo::Primitivo(TipoPrimitivo::U8 | TipoPrimitivo::I8 | TipoPrimitivo::Char)
    )
}
