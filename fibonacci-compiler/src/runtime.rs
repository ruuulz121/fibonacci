//! Runtime inicial da linguagem fibonacci.
//! Fornece funções nativas, registro de biblioteca padrão e gerenciamento
//! básico de memória (nesta versão, alocação simples sem GC ativo; o GC
//! tracing será implementado nas próximas versões).

use crate::vm::Valor;
use std::collections::HashMap;
use std::rc::Rc;
use std::cell::RefCell;

/// Registro de funções nativas disponíveis para a VM.
#[derive(Debug, Clone)]
pub struct FuncaoNativa {
    pub nome: String,
    pub aridade: usize,
}

/// Contexto de runtime: estado global da execução.
pub struct Runtime {
    pub funcoes_nativas: HashMap<String, FuncaoNativa>,
    pub modulos_carregados: HashMap<String, Rc<RefCell<Modulo>>>,
}

/// Módulo carregado em tempo de execução.
#[derive(Debug, Clone)]
pub struct Modulo {
    pub nome: String,
    pub variaveis: HashMap<String, Valor>,
}

impl Runtime {
    pub fn novo() -> Self {
        let mut rt = Self {
            funcoes_nativas: HashMap::new(),
            modulos_carregados: HashMap::new(),
        };
        rt.registrar_biblioteca_padrao();
        rt
    }

    fn registrar_biblioteca_padrao(&mut self) {
        // Funções de E/S
        self.registrar_nativa("print", 1);
        self.registrar_nativa("println", 1);
        self.registrar_nativa("ler_linha", 0);
        // Conversões
        self.registrar_nativa("string_para_inteiro", 1);
        self.registrar_nativa("inteiro_para_string", 1);
        // Canais (estub)
        self.registrar_nativa("canal_novo", 0);
        // Funções de array
        self.registrar_nativa("array_tamanho", 1);
        self.registrar_nativa("array_empurrar", 2);
    }

    fn registrar_nativa(&mut self, nome: &str, aridade: usize) {
        self.funcoes_nativas.insert(nome.to_string(), FuncaoNativa {
            nome: nome.to_string(),
            aridade,
        });
    }

    /// Busca uma função nativa pelo nome.
    pub fn buscar_nativa(&self, nome: &str) -> Option<&FuncaoNativa> {
        self.funcoes_nativas.get(nome)
    }

    /// Carrega um módulo da biblioteca padrão por nome.
    pub fn carregar_modulo(&mut self, nome: &str) -> Rc<RefCell<Modulo>> {
        if let Some(existente) = self.modulos_carregados.get(nome) {
            return existente.clone();
        }

        let modulo = match nome {
            "io" => Modulo::novo_io(),
            "json" => Modulo::novo_json(),
            "net" => Modulo::novo_net(),
            "fs" => Modulo::novo_fs(),
            "time" => Modulo::novo_time(),
            "test" => Modulo::novo_test(),
            _ => Modulo {
                nome: nome.to_string(),
                variaveis: HashMap::new(),
            },
        };

        let rc = Rc::new(RefCell::new(modulo));
        self.modulos_carregados.insert(nome.to_string(), rc.clone());
        rc
    }
}

impl Modulo {
    fn novo_io() -> Modulo {
        let mut v = HashMap::new();
        v.insert("print".to_string(), Valor::Nulo);
        v.insert("ler_linha".to_string(), Valor::Nulo);
        Modulo { nome: "io".to_string(), variaveis: v }
    }

    fn novo_json() -> Modulo {
        Modulo {
            nome: "json".to_string(),
            variaveis: HashMap::new(),
        }
    }

    fn novo_net() -> Modulo {
        Modulo {
            nome: "net".to_string(),
            variaveis: HashMap::new(),
        }
    }

    fn novo_fs() -> Modulo {
        Modulo {
            nome: "fs".to_string(),
            variaveis: HashMap::new(),
        }
    }

    fn novo_time() -> Modulo {
        Modulo {
            nome: "time".to_string(),
            variaveis: HashMap::new(),
        }
    }

    fn novo_test() -> Modulo {
        let mut v = HashMap::new();
        v.insert("assert_igual".to_string(), Valor::Nulo);
        Modulo { nome: "test".to_string(), variaveis: v }
    }
}

/// Erro do runtime.
#[derive(Debug)]
pub struct ErroRuntime {
    pub mensagem: String,
}

impl ErroRuntime {
    fn novo(mensagem: &str) -> Self {
        Self { mensagem: mensagem.to_string() }
    }
}

impl std::fmt::Display for ErroRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.mensagem)
    }
}
