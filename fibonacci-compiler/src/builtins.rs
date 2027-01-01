//! Registro genérico de built-ins (Fase 0).
//!
//! Fonte única de verdade dos built-ins da linguagem: nome, aridade, tipos
//! de parâmetros, tipo de retorno e como cada um é executado (chamada
//! nativa com id na VM, ou opcode dedicado de canal). O type checker, o
//! compilador de bytecode e a VM consultam esta tabela em vez de listas
//! de nomes espalhadas pelo código.
//!
//! ## Nomes com namespace
//!
//! Built-ins de biblioteca usam notação de ponto: `"fs.ler_arquivo"`.
//! O carregador de módulos (`modulos.rs`) resolve `fs::ler_arquivo`
//! para essa entrada — namespaces de módulos do usuário sempre têm
//! precedência (a entrada só é usada quando `fs` não é um módulo
//! importado nem um tipo), então o sistema de import de arquivos
//! `.fib` não é alterado.
//!
//! ## Estabilidade dos ids
//!
//! Os ids das chamadas nativas (`ID_*`) fazem parte do formato do
//! bytecode: mudar um id quebraria a compatibilidade. Novos built-ins
//! recebem o próximo id livre (atualmente 8).

use std::sync::OnceLock;

use crate::ast::{Tipo, TipoPrimitivo};

/// Como um built-in é executado.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExecucaoBuiltin {
    /// `ChamadaNativa` com este id (a VM despacha por id; o backend
    /// nativo despacha por nome e emite código específico por built-in).
    Nativa(u8),
    /// Opcode dedicado `CanalNovo` (capacidade 0 — canal síncrono).
    /// Argumentos, se houver, são ignorados (comportamento legado).
    CanalNovo,
    /// Opcode dedicado `CanalEnviar` — `send(canal, valor)`.
    CanalEnviar,
    /// Opcode dedicado `CanalReceber` — `recv(canal)`.
    CanalReceber,
}

/// Tipo de retorno de um built-in.
#[derive(Clone, Debug)]
pub enum RetornoBuiltin {
    /// Tipo fixo (igual para a chamada e para a referência nua).
    Fixo(Tipo),
    /// A chamada retorna o tipo do primeiro argumento (`array_empurrar`:
    /// o novo array tem o mesmo tipo do original); a referência nua
    /// mantém o tipo legado do mapa de assinaturas (`Unidade`).
    PrimeiroArg { referencia: Tipo },
}

/// Entrada de registro de um built-in.
#[derive(Clone, Debug)]
pub struct Builtin {
    /// Nome como escrito no código (`"print"`). Built-ins com
    /// namespace usam ponto (`"fs.ler_arquivo"`).
    pub nome: &'static str,
    /// Aridade da assinatura declarada (metadado; o compilador não a
    /// impõe em tempo de compilação — exceção legado: `array_empurrar`,
    /// checada no type checker).
    pub aridade: usize,
    /// Tipos dos parâmetros (assinatura da referência nua).
    pub parametros: Vec<Tipo>,
    /// Tipo de retorno.
    pub retorno: RetornoBuiltin,
    /// Como o built-in é executado.
    pub execucao: ExecucaoBuiltin,
}

impl Builtin {
    /// Tipo visível para uma referência nua do built-in (sem chamada):
    /// o retorno fixo ou, para `PrimeiroArg`, o tipo legado.
    pub fn tipo_referencia(&self) -> Tipo {
        match &self.retorno {
            RetornoBuiltin::Fixo(t) => t.clone(),
            RetornoBuiltin::PrimeiroArg { referencia } => referencia.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// Ids das chamadas nativas na VM (`Opcode::ChamadaNativa`). Estáveis.
// ---------------------------------------------------------------------------

pub const ID_PRINT: u8 = 0;
pub const ID_PRINTLN: u8 = 1;
pub const ID_LER_LINHA: u8 = 2;
pub const ID_STRING_PARA_INTEIRO: u8 = 3;
pub const ID_INTEIRO_PARA_STRING: u8 = 4;
pub const ID_ARRAY_TAMANHO: u8 = 5;
pub const ID_ARRAY_EMPURRAR: u8 = 6;
pub const ID_DORMIR: u8 = 7;
/// Primeiro built-in com namespace (v0.18.0): `time::agora()`.
pub const ID_TIME_AGORA: u8 = 8;
// Fase 2 (fs) — disponíveis na VM; o backend nativo dá erro claro.
pub const ID_FS_LER_ARQUIVO: u8 = 9;
pub const ID_FS_ESCREVER_ARQUIVO: u8 = 10;
pub const ID_FS_EXISTE: u8 = 11;
/// Paralelismo real (v0.23.0): `join(h)` espera o isolate `h`. Na VM espera
/// o isolate de verdade (thread); o nativo dá erro claro (fase futura).
pub const ID_JOIN: u8 = 12;

// ---------------------------------------------------------------------------
// Tabela
// ---------------------------------------------------------------------------

static BUILTINS: OnceLock<Vec<Builtin>> = OnceLock::new();

fn t_unidade() -> Tipo {
    Tipo::Primitivo(TipoPrimitivo::Unidade)
}
fn t_i32() -> Tipo {
    Tipo::Primitivo(TipoPrimitivo::I32)
}
fn t_i64() -> Tipo {
    Tipo::Primitivo(TipoPrimitivo::I64)
}
fn t_string() -> Tipo {
    Tipo::Primitivo(TipoPrimitivo::String)
}
fn t_vetor_unidade() -> Tipo {
    Tipo::Vetor(Box::new(t_unidade()))
}
fn t_canal_unidade() -> Tipo {
    Tipo::Canal(Box::new(t_unidade()))
}
fn t_bool() -> Tipo {
    Tipo::Primitivo(TipoPrimitivo::Bool)
}

/// Tabela completa de built-ins. Inicialização preguiçosa: `Tipo` usa
/// `Box` (não é constuído em contexto `const` em Rust estável).
pub fn todos() -> &'static [Builtin] {
    BUILTINS
        .get_or_init(|| {
            vec![
                Builtin {
                    nome: "print",
                    aridade: 1,
                    parametros: vec![t_string()],
                    retorno: RetornoBuiltin::Fixo(t_unidade()),
                    execucao: ExecucaoBuiltin::Nativa(ID_PRINT),
                },
                Builtin {
                    nome: "println",
                    aridade: 1,
                    parametros: vec![t_string()],
                    retorno: RetornoBuiltin::Fixo(t_unidade()),
                    execucao: ExecucaoBuiltin::Nativa(ID_PRINTLN),
                },
                Builtin {
                    nome: "ler_linha",
                    aridade: 0,
                    parametros: vec![],
                    retorno: RetornoBuiltin::Fixo(t_string()),
                    execucao: ExecucaoBuiltin::Nativa(ID_LER_LINHA),
                },
                Builtin {
                    nome: "string_para_inteiro",
                    aridade: 1,
                    parametros: vec![t_string()],
                    retorno: RetornoBuiltin::Fixo(t_i64()),
                    execucao: ExecucaoBuiltin::Nativa(ID_STRING_PARA_INTEIRO),
                },
                Builtin {
                    nome: "inteiro_para_string",
                    aridade: 1,
                    parametros: vec![t_i64()],
                    retorno: RetornoBuiltin::Fixo(t_string()),
                    execucao: ExecucaoBuiltin::Nativa(ID_INTEIRO_PARA_STRING),
                },
                Builtin {
                    nome: "array_tamanho",
                    aridade: 1,
                    parametros: vec![t_vetor_unidade()],
                    retorno: RetornoBuiltin::Fixo(t_i64()),
                    execucao: ExecucaoBuiltin::Nativa(ID_ARRAY_TAMANHO),
                },
                Builtin {
                    nome: "array_empurrar",
                    aridade: 2,
                    parametros: vec![t_vetor_unidade(), t_unidade()],
                    retorno: RetornoBuiltin::PrimeiroArg { referencia: t_unidade() },
                    execucao: ExecucaoBuiltin::Nativa(ID_ARRAY_EMPURRAR),
                },
                Builtin {
                    nome: "dormir",
                    aridade: 1,
                    parametros: vec![t_i32()],
                    retorno: RetornoBuiltin::Fixo(t_unidade()),
                    execucao: ExecucaoBuiltin::Nativa(ID_DORMIR),
                },
                Builtin {
                    nome: "canal_novo",
                    aridade: 0,
                    parametros: vec![],
                    retorno: RetornoBuiltin::Fixo(t_canal_unidade()),
                    execucao: ExecucaoBuiltin::CanalNovo,
                },
                Builtin {
                    nome: "send",
                    aridade: 2,
                    parametros: vec![t_canal_unidade(), t_unidade()],
                    retorno: RetornoBuiltin::Fixo(t_unidade()),
                    execucao: ExecucaoBuiltin::CanalEnviar,
                },
                Builtin {
                    nome: "recv",
                    aridade: 1,
                    parametros: vec![t_canal_unidade()],
                    retorno: RetornoBuiltin::Fixo(t_unidade()),
                    execucao: ExecucaoBuiltin::CanalReceber,
                },
                // --- Built-ins com namespace (resolvidos em modulos.rs:
                // `time::agora` → entrada "time.agora") ---
                Builtin {
                    nome: "time.agora",
                    aridade: 0,
                    parametros: vec![],
                    retorno: RetornoBuiltin::Fixo(t_i64()),
                    execucao: ExecucaoBuiltin::Nativa(ID_TIME_AGORA),
                },
                // --- Fase 2: fs (VM via std::fs; nativo dá erro claro) ---
                Builtin {
                    nome: "fs.ler_arquivo",
                    aridade: 1,
                    parametros: vec![t_string()],
                    retorno: RetornoBuiltin::Fixo(t_string()),
                    execucao: ExecucaoBuiltin::Nativa(ID_FS_LER_ARQUIVO),
                },
                Builtin {
                    nome: "fs.escrever_arquivo",
                    aridade: 2,
                    parametros: vec![t_string(), t_string()],
                    retorno: RetornoBuiltin::Fixo(t_unidade()),
                    execucao: ExecucaoBuiltin::Nativa(ID_FS_ESCREVER_ARQUIVO),
                },
                Builtin {
                    nome: "fs.existe",
                    aridade: 1,
                    parametros: vec![t_string()],
                    retorno: RetornoBuiltin::Fixo(t_bool()),
                    execucao: ExecucaoBuiltin::Nativa(ID_FS_EXISTE),
                },
                // --- Paralelismo real (v0.23.0) ---
                // join(h): resultado dinâmico (o que o isolate devolver).
                Builtin {
                    nome: "join",
                    aridade: 1,
                    parametros: vec![t_i64()],
                    retorno: RetornoBuiltin::Fixo(Tipo::Dinamico("join".to_string())),
                    execucao: ExecucaoBuiltin::Nativa(ID_JOIN),
                },
            ]
        })
        .as_slice()
}

/// Busca um built-in pelo nome (simples ou com namespace, `"fs.ler_arquivo"`).
pub fn buscar(nome: &str) -> Option<&'static Builtin> {
    todos().iter().find(|b| b.nome == nome)
}

/// Chave de busca de um built-in com namespace: `modulo::funcao` vira
/// `"modulo.funcao"` na tabela. Usada pelo carregador de módulos.
pub fn chave_namespace(modulo: &str, simbolo: &str) -> String {
    format!("{}.{}", modulo, simbolo)
}

// ---------------------------------------------------------------------------
// Testes de consistência da tabela
// ---------------------------------------------------------------------------

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn nomes_sao_unicos() {
        let mut vistos = std::collections::HashSet::new();
        for b in todos() {
            assert!(vistos.insert(b.nome), "nome duplicado: {}", b.nome);
        }
    }

    #[test]
    fn ids_nativos_sao_unicos_e_estaveis() {
        let mut vistos = std::collections::HashSet::new();
        for b in todos() {
            if let ExecucaoBuiltin::Nativa(id) = b.execucao {
                assert!(vistos.insert(id), "id nativo duplicado: {}", id);
                assert!(id <= ID_JOIN, "id {} fora do intervalo conhecido", id);
            }
        }
        // Compatibilidade de bytecode: os ids históricos não podem mudar.
        assert_eq!(ID_PRINT, 0);
        assert_eq!(ID_PRINTLN, 1);
        assert_eq!(ID_LER_LINHA, 2);
        assert_eq!(ID_STRING_PARA_INTEIRO, 3);
        assert_eq!(ID_INTEIRO_PARA_STRING, 4);
        assert_eq!(ID_ARRAY_TAMANHO, 5);
        assert_eq!(ID_ARRAY_EMPURRAR, 6);
        assert_eq!(ID_DORMIR, 7);
        assert_eq!(ID_TIME_AGORA, 8);
        assert_eq!(ID_FS_LER_ARQUIVO, 9);
        assert_eq!(ID_FS_ESCREVER_ARQUIVO, 10);
        assert_eq!(ID_FS_EXISTE, 11);
        assert_eq!(ID_JOIN, 12);
    }

    #[test]
    fn aridade_confere_com_parametros() {
        for b in todos() {
            assert_eq!(
                b.aridade,
                b.parametros.len(),
                "aridade divergente dos parâmetros em '{}'",
                b.nome
            );
        }
    }

    #[test]
    fn buscar_encontra_simples_e_rejeita_desconhecido() {
        assert!(buscar("print").is_some());
        assert!(buscar("dormir").is_some());
        assert!(buscar("canal_novo").is_some());
        assert!(buscar("nao_existe").is_none());
        // Convenção de namespace: `time.agora` (v0.18.0) e o módulo `fs`
        // (v0.19.0, Fase 2) registrados; demais bibliotecas ainda não.
        assert!(buscar("time.agora").is_some());
        assert!(buscar("fs.ler_arquivo").is_some());
        assert!(buscar("fs.escrever_arquivo").is_some());
        assert!(buscar("fs.existe").is_some());
        assert!(buscar("net.conectar").is_none());
    }

    #[test]
    fn chave_namespace_junta_com_ponto() {
        assert_eq!(chave_namespace("fs", "ler_arquivo"), "fs.ler_arquivo");
    }

    #[test]
    fn array_empurrar_e_o_unico_primeiro_arg() {
        let mut contagem = 0;
        for b in todos() {
            if let RetornoBuiltin::PrimeiroArg { .. } = b.retorno {
                contagem += 1;
                assert_eq!(b.nome, "array_empurrar");
            }
        }
        assert_eq!(contagem, 1);
    }
}
