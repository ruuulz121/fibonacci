//! Bytecode da máquina virtual fibonacci (versão 0.2).
//! Define o conjunto de instruções e o formato do chunk.
//! Novidades na v0.2:
//!   - ChamarFuncao / RetornarFuncao: chamadas de função reais com frames
//!   - CriarFuturo / Suspender / Resumir: corrotinas async/await
//!   - CanalNovo / CanalEnviar / CanalReceber: canais CSP com buffer

use std::collections::HashMap;

use crate::ast::Tipo;

/// Metadados de uma função externa (FFI) registrada no chunk.
#[derive(Debug, Clone)]
pub struct FuncaoExternaInfo {
    pub nome: String,
    pub biblioteca: String,
    pub parametros: Vec<Tipo>,
    pub retorno: Tipo,
    pub variadica: bool,
}

/// Instruções de bytecode da VM fibonacci.
/// Design: máquina baseada em pilha, simples e fácil de interpretar/JIT no futuro.
#[derive(Debug, Clone, PartialEq)]
pub enum Instrucao {
    // Constantes e variáveis
    CarregarConstante,      // empurra constante do pool de constantes
    CarregarLocal,          // carrega variável local por índice
    ArmazenarLocal,         // armazena no topo da pilha na variável local por índice
    CarregarGlobal,         // carrega variável global
    ArmazenarGlobal,        // armazena em variável global

    // Pilha
    Pop,                    // remove o topo
    Dup,                    // duplica o topo

    // Aritmética
    Adicionar,
    Subtrair,
    Multiplicar,
    Dividir,
    Resto,
    Negar,                  // unário -

    // Lógica
    Nao,                    // unário !
    E,                      // &&
    Ou,                     // ||

    // Comparação
    Igual,
    Diferente,
    Menor,
    Maior,
    MenorOuIgual,
    MaiorOuIgual,

    // Controle de fluxo
    Pulo,                   // salto incondicional
    PuloSeFalso,            // desvia se topo for falso

    // Chamadas de função reais (v0.2)
    ChamarFuncao,           // chama função por índice na tabela de símbolos (N args no byte seguinte)
    RetornarFuncao,         // retorna da função atual, restaura frame do chamador

    // Estruturas de dados
    CriarArray,             // cria array com N elementos da pilha
    Indice,                 // acessa objeto[indice]
    AtribuirIndice,         // objeto[indice] = valor
    CriarEstrutura,         // cria struct com N campos
    AcessoCampo,            // objeto.campo
    AtribuirCampo,          // objeto.campo = valor

    // Funções e closures (v0.21.0)
    CriarFechamento,        // cria closure: func_idx(u8), n(u8), assincrono(u8), n×(dest_slot u8, src_slot u8)
    ChamarFechamento,       // chama closure no topo da pilha: n_args(u8)
    Celular,                // promove local a célula compartilhada: slot(u8) (pop do valor)
    Spawn,                  // paralelismo real (v0.23.0): func_idx(u8), n_args(u8) — cria isolate

    // Canais / concorrência (v0.2)
    CanalNovo,              // cria canal com buffer opcional (tamanho no byte seguinte)
    CanalEnviar,            // send(chan, valor) - bloqueia se buffer cheio
    CanalReceber,           // recv(chan) - bloqueia se buffer vazio

    // Async / await (v0.2)
    CriarFuturo,            // transforma corpo async em Future (endereço no byte seguinte)
    Suspender,              // suspende corrotina atual (await)
    Resumir,                // retoma corrotina suspensa
    ChamarAsync,            // chama função async: cria corrotina + futuro (índice e nº de args)
    ChamarMetodo,           // chamada de método obj.m(args): dispatch pela tabela de impls

    // Tratamento de erros
    Tentar,                 // marca ponto de tratamento de erro
    Tratar,                 // handler de erro
    PropagarErro,           // operador `?`
    LimparTentar,           // remove o handler registrado (caminho de sucesso do try)

    // FFI / extern
    ChamadaNativa,          // chama função nativa registrada no runtime (built-ins)
    ChamadaExterna,         // chama função externa (FFI) por índice em funcoes_externas

    Fim,                    // fim do programa
}

/// Chunk: unidade de bytecode serializável.
#[derive(Debug, Clone)]
pub struct Chunk {
    pub codigo: Vec<u8>,
    pub constantes: Vec<ValorConstante>,
    pub linhas: Vec<usize>, // mapeamento de índice de byte para linha-fonte (debug)
    pub enderecos_funcoes: Vec<usize>, // endereço de cada função no bytecode (v0.2)
    /// Tabela de funções externas (FFI) referenciadas por `ChamadaExterna`.
    pub funcoes_externas: Vec<FuncaoExternaInfo>,
    /// Tabela de dispatch de métodos: chave `"Tipo.metodo"` -> índice na
    /// tabela de símbolos (usado pelo opcode `ChamarMetodo`).
    pub tabelas_impl: HashMap<String, usize>,
}

impl Chunk {
    pub fn novo() -> Self {
        Self {
            codigo: Vec::new(),
            constantes: Vec::new(),
            linhas: Vec::new(),
            enderecos_funcoes: Vec::new(),
            funcoes_externas: Vec::new(),
            tabelas_impl: HashMap::new(),
        }
    }

    pub fn escrever(&mut self, byte: u8, linha: usize) {
        self.codigo.push(byte);
        self.linhas.push(linha);
    }

    pub fn codigo_slice(&self) -> &[u8] {
        &self.codigo
    }

    pub fn adicionar_constante(&mut self, valor: ValorConstante) -> usize {
        self.constantes.push(valor);
        self.constantes.len() - 1
    }
}

/// Constantes armazenadas no pool do chunk.
#[derive(Debug, Clone)]
pub enum ValorConstante {
    Inteiro(i64),
    Flutuante(f64),
    Booleano(bool),
    Texto(String),
    /// Literal de caractere (v0.25.0): mantido como caractere — o print da
    /// VM imprime o caractere (antes virava Inteiro e imprimia o código,
    /// divergindo do nativo e do próprio `print(s[0])`).
    Caractere(char),
    Nulo,
    Unidade,
}

/// Codificação das instruções em bytes (opcodes).
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(u8)]
pub enum Opcode {
    CarregarConstante = 0x01,
    CarregarLocal     = 0x02,
    ArmazenarLocal    = 0x03,
    CarregarGlobal    = 0x04,
    ArmazenarGlobal   = 0x05,
    Pop               = 0x06,
    Dup               = 0x07,
    Adicionar         = 0x10,
    Subtrair          = 0x11,
    Multiplicar       = 0x12,
    Dividir           = 0x13,
    Resto             = 0x14,
    Negar             = 0x15,
    Nao               = 0x16,
    E                 = 0x17,
    Ou                = 0x18,
    Igual             = 0x19,
    Diferente         = 0x1A,
    Menor             = 0x1B,
    Maior             = 0x1C,
    MenorOuIgual      = 0x1D,
    MaiorOuIgual      = 0x1E,
    Pulo              = 0x20,
    PuloSeFalso       = 0x21,
    // Chamadas de função reais (v0.2)
    ChamarFuncao      = 0x22,
    RetornarFuncao    = 0x23,
    // Estruturas de dados
    CriarArray        = 0x30,
    Indice            = 0x31,
    AtribuirIndice    = 0x32,
    CriarEstrutura    = 0x33,
    AcessoCampo       = 0x34,
    AtribuirCampo     = 0x35,
    // Funções e closures (v0.21.0)
    CriarFechamento   = 0x40,
    ChamarFechamento  = 0x41,
    Celular           = 0x42,
    // Paralelismo real (v0.23.0)
    Spawn             = 0x43,
    // Canais / concorrência (v0.2)
    CanalNovo         = 0x50,
    CanalEnviar       = 0x51,
    CanalReceber      = 0x52,
    // Async / await (v0.2)
    CriarFuturo       = 0x60,
    Suspender         = 0x61,
    Resumir           = 0x62,
    ChamarAsync       = 0x64,
    ChamarMetodo      = 0x65,
    // Tratamento de erros
    Tentar            = 0x70,
    Tratar            = 0x71,
    PropagarErro      = 0x72,
    LimparTentar      = 0x73,
    // FFI / extern
    ChamadaNativa     = 0x80,
    ChamadaExterna    = 0x81,
    Fim               = 0xFF,
}
