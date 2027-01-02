//! Árvore Sintática Abstrata (AST) da linguagem fibonacci.
//! Cada nó representa uma construção da linguagem, conforme a EBNF da Etapa 2.

/// Declaração de nível superior de um módulo.
#[derive(Debug, Clone)]
pub enum Declaracao {
    VariavelGlobal {
        publico: bool,
        mutavel: bool,
        nome: String,
        tipo: Tipo,
        valor: Expressao,
    },
    Constante {
        publico: bool,
        nome: String,
        tipo: Tipo,
        valor: Expressao,
    },
    Funcao {
        publico: bool,
        assincrono: bool,
        nome: String,
        parametros_tipo: Vec<(String, Tipo)>, // para genéricos futuro
        parametros: Vec<(String, Tipo)>,
        retorno: Option<Tipo>,
        corpo: Bloco,
    },
    Estrutura {
        publico: bool,
        nome: String,
        parametros_tipo: Vec<(String, Tipo)>,
        campos: Vec<(String, Tipo)>,
    },
    Enumeracao {
        publico: bool,
        nome: String,
        parametros_tipo: Vec<(String, Tipo)>,
        variacoes: Vec<VariacaoEnum>,
    },
    TipoAlias {
        nome: String,
        tipo: Tipo,
    },
    Trait {
        publico: bool,
        nome: String,
        metodos: Vec<AssinaturaMetodo>,
    },
    Impl {
        tipo_alvo: String,
        para_tipo: Option<String>,
        metodos: Vec<DeclFuncao>, // reutiliza estrutura de função
    },
    Importacao {
        /// Caminho do módulo (`util`, `utils.matematica` ou `"caminho/arquivo.fib"`).
        modulo: String,
        /// Pares (símbolo de origem, nome local) usados por `from ... import { ... }`.
        /// Vazio em `import modulo;` e `import modulo as apelido;`.
        simbolos: Vec<(String, String)>,
        /// Apelido de namespace em `import modulo as apelido;`.
        alias: Option<String>,
    },
    FuncaoExterna {
        nome: String,
        biblioteca: String, // ex: "C"
        parametros: Vec<(String, Tipo)>,
        retorno: Option<Tipo>,
        variadica: bool, // true quando a assinatura termina em `...`
    },
}

/// Variação de um enum (ex: `Some(T)`, `None`).
#[derive(Debug, Clone)]
pub struct VariacaoEnum {
    pub nome: String,
    pub tipos: Vec<Tipo>,
}

/// Assinatura de método em um trait.
#[derive(Debug, Clone)]
pub struct AssinaturaMetodo {
    pub nome: String,
    pub parametros: Vec<(String, Tipo)>,
    pub retorno: Option<Tipo>,
}

/// Declaração de função (usada também dentro de impl).
#[derive(Debug, Clone)]
pub struct DeclFuncao {
    pub assincrono: bool,
    pub nome: String,
    pub parametros: Vec<(String, Tipo)>,
    pub retorno: Option<Tipo>,
    pub corpo: Bloco,
}

/// Bloco de comandos { ... }.
#[derive(Debug, Clone, PartialEq)]
pub struct Bloco {
    pub comandos: Vec<Comando>,
}

/// Comando dentro de um bloco.
#[derive(Debug, Clone, PartialEq)]
pub enum Comando {
    DeclaracaoLocal {
        mutavel: bool,
        nome: String,
        tipo: Option<Tipo>,
        valor: Expressao,
    },
    Expressao(Expressao),
    While {
        condicao: Expressao,
        corpo: Bloco,
    },
    Loop {
        corpo: Bloco,
    },
    /// `break;` — interrompe o laço mais próximo.
    Quebra,
    /// `continue;` — pula para a próxima iteração do laço mais próximo.
    Continuar,
}

/// Expressão da linguagem.
#[derive(Debug, Clone, PartialEq)]
pub enum Expressao {
    Literal(Literal),
    Identificador(String),
    Chamada {
        funcao: Box<Expressao>,
        argumentos: Vec<Expressao>,
    },
    Metodo {
        objeto: Box<Expressao>,
        metodo: String,
        argumentos: Vec<Expressao>,
    },
    Campo {
        objeto: Box<Expressao>,
        campo: String,
    },
    Indexacao {
        objeto: Box<Expressao>,
        indice: Box<Expressao>,
    },
    Bloco(Bloco),
    Atribuicao {
        alvo: String,
        valor: Box<Expressao>,
    },
    AtribuicaoComposta {
        operador: OperadorBinario,
        alvo: String,
        valor: Box<Expressao>,
    },
    Binario {
        esquerda: Box<Expressao>,
        operador: OperadorBinario,
        direita: Box<Expressao>,
    },
    Unario {
        operador: OperadorUnario,
        operando: Box<Expressao>,
    },
    If {
        condicao: Box<Expressao>,
        entao: Bloco,
        senao: Option<Bloco>,
    },
    Match {
        expressao: Box<Expressao>,
        ramos: Vec<RamoMatch>,
    },
    Try {
        bloco: Bloco,
        tratamentos: Vec<(Pattern, Bloco)>,
        senao: Option<Bloco>,
    },
    PropagarErro(Box<Expressao>), // operador `?`: propaga Nulo como erro capturável
    ConstrucaoEstrutura {
        nome: String,
        campos: Vec<(String, Expressao)>,
    },
    ConstrucaoArray {
        elementos: Vec<Expressao>,
    },
    ArrayRepetido {
        elemento: Box<Expressao>,
        tamanho: Box<Expressao>,
    },
    ConstrucaoEnum {
        enum_nome: String,
        variacao: String,
        argumentos: Vec<Expressao>,
    },
    Esperar(Box<Expressao>),      // await expr
    EnviarCanal(Box<Expressao>),  // send expr
    ReceberCanal(Box<Expressao>), // recv expr
    /// Caminho qualificado `modulo::simbolo` (resolvido pelo carregador de módulos).
    CaminhoModulo { modulo: String, simbolo: String },
    /// Lambda (fechamento): `fn(params): tipo { corpo }` como expressão
    /// (v0.21.0). Captura as variáveis locais da função envolvente por
    /// referência (células compartilhadas — dois closures sobre a mesma
    /// variável compartilham o estado). Suportado nos dois backends desde a
    /// v0.22.0 (nativo) — chamadas completas na v0.27.0.
    /// `assincrono` (v0.29.0): `async fn(...)` — a chamada cria corrotina +
    /// futuro (o `await` desempacota o valor), como numa `async fn` nomeada.
    Fechamento {
        parametros: Vec<(String, Tipo)>,
        // Boxado: `Tipo::Array` carrega `Expressao` inline — um `Option<Tipo>`
        // direto aqui fecharia um ciclo infinito de tamanhos.
        retorno: Option<Box<Tipo>>,
        corpo: Bloco,
        assincrono: bool,
    },
    /// `spawn nome(args)` — paralelismo real (v0.23.0): roda a função
    /// nomeada em um ISOLATE (thread + instância própria de VM) e devolve o
    /// identificador do isolate (para `join(h)`). Comunicação com o isolate:
    /// canais compartilhados (Canal é portável) ou o resultado em `join`.
    Spawn {
        nome: String,
        argumentos: Vec<Expressao>,
    },
    Retorno { valor: Option<Box<Expressao>> }, // return expr;
}

/// Literal de valor.
#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    Inteiro(i64),
    Flutuante(f64),
    Caractere(char),
    Texto(String),
    Booleano(bool),
    Nulo,
}

/// Operadores binários.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OperadorBinario {
    Mais, Menos, Vezes, Divisao, Modulo,
    Igual, Diferente, Menor, Maior, MenorIgual, MaiorIgual,
    E, Ou,
}

/// Operadores unários.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OperadorUnario {
    Nao, Menos, Mais, Esperar, Enviar, Receber,
}

/// Padrão (pattern) para match.
#[derive(Debug, Clone, PartialEq)]
pub enum Pattern {
    Literal(Literal),
    Identificador(String),
    Curinga,
    Tupla(Vec<Pattern>),
    ConstrutorEnum { enum_nome: String, variacao: String, argumentos: Vec<Pattern> },
}

/// Tipo de dados da linguagem.
#[derive(Debug, Clone, PartialEq)]
pub enum Tipo {
    Primitivo(TipoPrimitivo),
    Nomeado(String), // struct, enum, tipo definido pelo usuário
    Generico(String), // parâmetro de tipo T, U, etc.
    Array { elemento: Box<Tipo>, tamanho: Expressao }, // [T; N]
    Vetor(Box<Tipo>), // Vec<T>
    Tupla(Vec<Tipo>),
    Funcao(Vec<Tipo>, Box<Tipo>), // fn(Args) -> Ret
    Canal(Box<Tipo>), // Chan<T>
    Resultado(Box<Tipo>, Box<Tipo>), // Result<T, E>
    Opcao(Box<Tipo>), // Option<T>
    Futuro(Box<Tipo>), // Future<T>
    Dinamico(String), // dyn Trait
    Ponteiro(Box<Tipo>), // *T (ponteiro para FFI com C)
}

/// Tipos primitivos.
#[derive(Debug, Clone, PartialEq)]
pub enum TipoPrimitivo {
    I8, I16, I32, I64,
    U8, U16, U32, U64,
    F32, F64,
    Bool, Char,
    String,
    Nulo, // Null
    Unidade, // Unit
}

/// Ramo de match.
#[derive(Debug, Clone, PartialEq)]
pub struct RamoMatch {
    pub padrao: Pattern,
    pub corpo: Expressao,
}
