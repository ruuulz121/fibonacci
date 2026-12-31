//! Máquina virtual (VM) da linguagem fibonacci (versão 0.2).
//! Interpreta o bytecode gerado pelo compilador usando uma pilha de execução.
//! Novidades na v0.2:
//!   - Múltiplos frames de chamada (ChamarFuncao / RetornarFuncao)
//!   - Canais CSP com buffer (CanalNovo / CanalEnviar / CanalReceber)
//!   - Corrotinas async/await (CriarFuturo / Suspender / Resumir)
//!   - Tabela de símbolos para saltar para endereços de função

use crate::bytecode::{Chunk, Instrucao, Opcode, ValorConstante};
use crate::ffi::Ffi;
use std::collections::HashMap;
use std::rc::Rc;
use std::cell::RefCell;

/// Valor em tempo de execução na VM.
#[derive(Debug, Clone, PartialEq)]
pub enum Valor {
    Inteiro(i64),
    Flutuante(f64),
    Booleano(bool),
    Caractere(char),
    Texto(Rc<String>),
    Nulo,
    Unidade,
    Funcao(usize), // índice da função na tabela de símbolos
    Array(Vec<Valor>),
    Estrutura(HashMap<String, Valor>),
    Canal(usize), // identificador de canal no runtime
    Futuro(usize), // identificador de futuro no runtime
}

/// Frame de chamada na pilha de execução.
#[derive(Debug)]
struct Frame {
    ip: usize, // instruction pointer
    locais: Vec<Valor>,
}

/// Canal de comunicação CSP com buffer.
struct Canal {
    buffer: Vec<Valor>,
    capacidade: usize,
}

/// Futuro (promise) para corrotinas async.
struct Futuro {
    valor: Option<Valor>,
    concluido: bool,
    corrotina_bloqueada: Option<usize>, // índice do frame esperando este futuro
    endereco_corrotina: usize,          // endereço no bytecode para executar a corrotina
}

/// Erro de execução.
#[derive(Debug)]
pub struct ErroExecucao {
    pub mensagem: String,
}

impl ErroExecucao {
    fn novo(mensagem: &str) -> Self {
        Self { mensagem: mensagem.to_string() }
    }
}

impl std::fmt::Display for ErroExecucao {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.mensagem)
    }
}

pub struct VM {
    chunk: Rc<Chunk>,
    pilha: Vec<Valor>,
    globais: HashMap<String, Valor>,
    frames: Vec<Frame>,
    canais: HashMap<usize, Canal>,
    futuros: HashMap<usize, Futuro>,
    proximo_id_canal: usize,
    proximo_id_futuro: usize,
    // Fila de corrotinas prontas para executar (executor simples)
    fila_corrotinas: Vec<usize>, // índices de frames na pilha de frames
    // Filas de corrotinas bloqueadas
    fila_bloqueados_envio: HashMap<usize, Vec<usize>>,      // canal -> frames esperando para enviar
    fila_bloqueados_recebimento: HashMap<usize, Vec<usize>>, // canal -> frames esperando para receber
    frame_atual: Option<usize>,
    // Resolvedor de símbolos C (dlopen/dlsym) para chamadas extern "C".
    ffi: Ffi,
    // Pilha de handlers de erro (try/handle): (ip_do_handler, ip_apos_tentar)
    handlers_erro: Vec<(usize, usize)>,
}

impl VM {
    pub fn novo() -> Self {
        Self {
            chunk: Rc::new(Chunk::novo()),
            pilha: Vec::new(),
            globais: HashMap::new(),
            frames: Vec::new(),
            canais: HashMap::new(),
            futuros: HashMap::new(),
            proximo_id_canal: 0,
            proximo_id_futuro: 0,
            fila_corrotinas: Vec::new(),
            fila_bloqueados_envio: HashMap::new(),
            fila_bloqueados_recebimento: HashMap::new(),
            frame_atual: None,
            ffi: Ffi::novo(),
            handlers_erro: Vec::new(),
        }
    }

    /// Executa um chunk de bytecode.
    /// O chunk deve conter uma função main no índice 0 da tabela de símbolos,
    /// ou o primeiro bloco de código é executado diretamente.
    pub fn executar(&mut self, chunk: &Chunk) -> Result<(), ErroExecucao> {
        self.chunk = Rc::new(chunk.clone());

        // Inicializa com um frame principal (main)
        self.frames.push(Frame {
            ip: 0,
            locais: Vec::new(),
        });
        self.frame_atual = Some(0);

        // Loop principal do executor
        loop {
            let frame_idx = match self.frame_atual {
                Some(idx) => idx,
                None => {
                    // Sem frame atual, tenta pegar da fila de corrotinas
                    if let Some(proximo) = self.fila_corrotinas.first() {
                        let idx = *proximo;
                        self.fila_corrotinas.remove(0);
                        self.frame_atual = Some(idx);
                        idx
                    } else {
                        break; // Não há mais corrotinas
                    }
                }
            };

            if frame_idx >= self.frames.len() {
                self.frame_atual = None;
                continue;
            }

            let ip_atual = self.frames[frame_idx].ip;
            let byte = match self.chunk.codigo.get(ip_atual) {
                Some(b) => *b,
                None => return Err(ErroExecucao::novo("Bytecode inesperadamente finalizado")),
            };

            let opcode = match Opcode::from_byte(byte) {
                Some(op) => op,
                None => return Err(ErroExecucao::novo(&format!("Opcode inválido: 0x{:02X}", byte))),
            };


            // Avança o IP antes de executar
            self.frames[frame_idx].ip += 1;

            match opcode {
                Opcode::CarregarConstante => {
                    let indice = self.ler_byte(frame_idx)? as usize;
                    let constante = self.chunk.constantes.get(indice).cloned()
                        .ok_or_else(|| ErroExecucao::novo("Constante não encontrada"))?;
                    self.pilha.push(valor_da_constante(&constante));
                }
                Opcode::CarregarLocal => {
                    let indice = self.ler_byte(frame_idx)? as usize;
                    let valor = self.obter_local(frame_idx, indice)?;
                    self.pilha.push(valor);
                }
                Opcode::ArmazenarLocal => {
                    let indice = self.ler_byte(frame_idx)? as usize;
                    let valor = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    self.definir_local(frame_idx, indice, valor);
                }
                Opcode::CarregarGlobal => {
                    let indice = self.ler_byte(frame_idx)? as usize;
                    let nome = format!("global_{}", indice);
                    let valor = self.globais.get(&nome).cloned()
                        .unwrap_or(Valor::Nulo);
                    self.pilha.push(valor);
                }
                Opcode::ArmazenarGlobal => {
                    let indice = self.ler_byte(frame_idx)? as usize;
                    let valor = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    let nome = format!("global_{}", indice);
                    self.globais.insert(nome, valor);
                }
                Opcode::Pop => {
                    self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                }
                Opcode::Dup => {
                    let topo = self.pilha.last().cloned()
                        .ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    self.pilha.push(topo);
                }
                Opcode::Adicionar => {
                    let b = self.pilha_pop_num()?;
                    let a = self.pilha_pop_num()?;
                    self.pilha.push(a.somar(b));
                }
                Opcode::Subtrair => {
                    let b = self.pilha_pop_num()?;
                    let a = self.pilha_pop_num()?;
                    self.pilha.push(a.subtrair(b));
                }
                Opcode::Multiplicar => {
                    let b = self.pilha_pop_num()?;
                    let a = self.pilha_pop_num()?;
                    self.pilha.push(a.multiplicar(b));
                }
                Opcode::Dividir => {
                    let b = self.pilha_pop_num()?;
                    let a = self.pilha_pop_num()?;
                    if let (Numero::Int(_), Numero::Int(0)) = (a, b) {
                        return Err(ErroExecucao::novo("Divisão por zero"));
                    }
                    self.pilha.push(a.dividir(b));
                }
                Opcode::Resto => {
                    let b = self.pilha_pop_num()?;
                    let a = self.pilha_pop_num()?;
                    if let (Numero::Int(_), Numero::Int(0)) = (a, b) {
                        return Err(ErroExecucao::novo("Divisão por zero"));
                    }
                    self.pilha.push(a.resto(b));
                }
                Opcode::Negar => {
                    let a = self.pilha_pop_num()?;
                    self.pilha.push(match a {
                        Numero::Int(n) => Valor::Inteiro(n.wrapping_neg()),
                        Numero::Float(f) => Valor::Flutuante(-f),
                    });
                }
                Opcode::Nao => {
                    let a = self.pilha_pop_booleano()?;
                    self.pilha.push(Valor::Booleano(!a));
                }
                Opcode::E => {
                    let b = self.pilha_pop_booleano()?;
                    let a = self.pilha_pop_booleano()?;
                    self.pilha.push(Valor::Booleano(a && b));
                }
                Opcode::Ou => {
                    let b = self.pilha_pop_booleano()?;
                    let a = self.pilha_pop_booleano()?;
                    self.pilha.push(Valor::Booleano(a || b));
                }
                Opcode::Igual => {
                    let b = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    let a = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    self.pilha.push(Valor::Booleano(a == b));
                }
                Opcode::Diferente => {
                    let b = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    let a = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    self.pilha.push(Valor::Booleano(a != b));
                }
                Opcode::Menor => {
                    let b = self.pilha_pop_num()?;
                    let a = self.pilha_pop_num()?;
                    self.pilha.push(Valor::Booleano(a.comparar(b).map(|o| o.is_lt()).unwrap_or(false)));
                }
                Opcode::Maior => {
                    let b = self.pilha_pop_num()?;
                    let a = self.pilha_pop_num()?;
                    self.pilha.push(Valor::Booleano(a.comparar(b).map(|o| o.is_gt()).unwrap_or(false)));
                }
                Opcode::MenorOuIgual => {
                    let b = self.pilha_pop_num()?;
                    let a = self.pilha_pop_num()?;
                    self.pilha.push(Valor::Booleano(a.comparar(b).map(|o| o.is_le()).unwrap_or(false)));
                }
                Opcode::MaiorOuIgual => {
                    let b = self.pilha_pop_num()?;
                    let a = self.pilha_pop_num()?;
                    self.pilha.push(Valor::Booleano(a.comparar(b).map(|o| o.is_ge()).unwrap_or(false)));
                }
                Opcode::Pulo => {
                    // Deslocamento relativo ao byte seguinte ao operando (i16 com sinal).
                    let deslocamento = self.ler_endereço(frame_idx)?;
                    self.frames[frame_idx].ip =
                        (self.frames[frame_idx].ip as i64 + deslocamento as i64) as usize;
                }
                Opcode::PuloSeFalso => {
                    let deslocamento = self.ler_endereço(frame_idx)?;
                    let condicao = self.pilha_pop_booleano()?;
                    if !condicao {
                        self.frames[frame_idx].ip =
                            (self.frames[frame_idx].ip as i64 + deslocamento as i64) as usize;
                    }
                }
                // ===== CHAMADAS DE FUNÇÃO REAIS (v0.2) =====
                Opcode::ChamarFuncao => {
                    let indice_funcao = self.ler_byte(frame_idx)? as usize;
                    let num_args = self.ler_byte(frame_idx)? as usize;

                    // Busca o endereço real da função no chunk
                    let endereco_funcao = self.chunk.enderecos_funcoes.get(indice_funcao)
                        .copied()
                        .ok_or_else(|| ErroExecucao::novo(&format!(
                            "Função {} não encontrada no chunk", indice_funcao
                        )))?;

                    // Empilha argumentos (já estão na pilha, empurrados pelo compilador)
                    let mut args = Vec::new();
                    for _ in 0..num_args {
                        if let Some(v) = self.pilha.pop() {
                            args.push(v);
                        }
                    }
                    args.reverse();

                    // Cria novo frame para a função
                    let novo_frame = Frame {
                        ip: endereco_funcao,
                        locais: args,
                    };
                    self.frames.push(novo_frame);
                    self.frame_atual = Some(self.frames.len() - 1);
                }
                Opcode::RetornarFuncao => {
                    let valor_retorno = self.pilha.pop().unwrap_or(Valor::Unidade);
                    let frame_encerrado_idx = frame_idx;
                    self.frames.remove(frame_encerrado_idx);

                    if self.frames.is_empty() {
                        self.pilha.push(valor_retorno);
                        break;
                    }

                    // Ajusta frame_atual se necessário
                    if let Some(atual) = self.frame_atual {
                        if atual >= self.frames.len() {
                            self.frame_atual = Some(self.frames.len() - 1);
                        }
                    }

                    // Coloca o resultado na pilha do frame chamador
                    self.pilha.push(valor_retorno);
                }
                // ===== CANAIS CSP (v0.2) =====
                Opcode::CanalNovo => {
                    let capacidade = self.ler_byte(frame_idx)? as usize;
                    let id = self.proximo_id_canal;
                    self.proximo_id_canal += 1;
                    self.canais.insert(id, Canal {
                        buffer: Vec::new(),
                        capacidade,
                    });
                    self.pilha.push(Valor::Canal(id));
                }
                Opcode::CanalEnviar => {
                    let valor = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    let id_canal = match self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))? {
                        Valor::Canal(id) => id,
                        _ => return Err(ErroExecucao::novo("Enviar em não-canal")),
                    };

                    if let Some(canal) = self.canais.get_mut(&id_canal) {
                        if canal.capacidade == 0 {
                            // Canal síncrono (sem buffer): rende controle para permitir recebimento
                            // Em uma implementação completa, bloquearia até alguém receber
                            canal.buffer.push(valor);
                        } else if canal.buffer.len() < canal.capacidade {
                            canal.buffer.push(valor);
                        } else {
                            // Buffer cheio: suspende a corrotina (fila de bloqueio)
                            self.fila_bloqueados_envio
                                .entry(id_canal)
                                .or_default()
                                .push(frame_idx);
                            // Salta para próxima corrotina disponível
                            self.proximo_frame_disponivel();
                            continue;
                        }
                    }
                }
                Opcode::CanalReceber => {
                    let id_canal = match self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))? {
                        Valor::Canal(id) => id,
                        _ => return Err(ErroExecucao::novo("Receber em não-canal")),
                    };

                    if let Some(canal) = self.canais.get_mut(&id_canal) {
                        if let Some(valor) = canal.buffer.first() {
                            let valor = canal.buffer.remove(0);
                            self.pilha.push(valor);

                            // Desbloqueia uma corrotina esperando para enviar (canal síncrono ou buffer tinha espaço)
                            if let Some(bloqueados) = self.fila_bloqueados_envio.get_mut(&id_canal) {
                                if let Some(bloqueado_idx) = bloqueados.pop() {
                                    self.fila_corrotinas.push(bloqueado_idx);
                                }
                            }
                        } else if canal.capacidade == 0 {
                            // Canal síncrono vazio: suspende até alguém enviar
                            self.fila_bloqueados_recebimento
                                .entry(id_canal)
                                .or_default()
                                .push(frame_idx);
                            self.proximo_frame_disponivel();
                            continue;
                        } else {
                            // Canal com buffer vazio: retorna Nulo (não bloqueia nesta versão)
                            self.pilha.push(Valor::Nulo);
                        }
                    }
                }
                // ===== ASYNC / AWAIT (v0.2) =====
                Opcode::CriarFuturo => {
                    let endereco_corrotina = self.ler_byte(frame_idx)? as usize;
                    let id = self.proximo_id_futuro;
                    self.proximo_id_futuro += 1;
                    self.futuros.insert(id, Futuro {
                        valor: None,
                        concluido: false,
                        corrotina_bloqueada: None,
                        endereco_corrotina,
                    });
                    self.pilha.push(Valor::Futuro(id));
                }
                Opcode::Suspender => {
                    // await futuro: suspende a corrotina atual
                    let futuro_id = match self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))? {
                        Valor::Futuro(id) => id,
                        _ => return Err(ErroExecucao::novo("Await em não-futuro")),
                    };

                    if let Some(futuro) = self.futuros.get(&futuro_id) {
                        if futuro.concluido {
                            // Futuro já concluído: pega o valor e continua
                            if let Some(valor) = futuro.valor.clone() {
                                self.pilha.push(valor);
                            } else {
                                self.pilha.push(Valor::Unidade);
                            }
                        } else {
                            // Bloqueia a corrotina atual esperando o futuro
                            self.futuros.get_mut(&futuro_id).unwrap().corrotina_bloqueada = Some(frame_idx);
                            self.proximo_frame_disponivel();
                            continue;
                        }
                    } else {
                        self.pilha.push(Valor::Unidade);
                    }
                }
                Opcode::Resumir => {
                    // Retoma uma corrotina suspensa (usado internamente pelo executor)
                    let _futuro_id = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    self.pilha.push(Valor::Unidade);
                }
                // ===== ERROS / FFI =====
                Opcode::Tentar => {
                    // Empilha o IP do handler para captura de erros.
                    // O IP do handler é lido do bytecode (2 bytes após Tentar).
                    let ip_atual = self.frames[frame_idx].ip;
                    let ip_handler_lo = self.ler_byte(frame_idx)? as usize;
                    let ip_handler_hi = self.ler_byte(frame_idx)? as usize;
                    let ip_handler = ip_handler_lo | (ip_handler_hi << 8);
                    self.handlers_erro.push((ip_handler, ip_atual));
                }
                Opcode::Tratar => {
                    // Início de um handler. Remove o handler da pilha (já foi tratado).
                    if !self.handlers_erro.is_empty() {
                        self.handlers_erro.pop();
                    }
                }
                Opcode::PropagarErro => {
                    // Propaga o erro para o handler mais próximo.
                    // Se não houver handler, retorna erro da execução.
                    if let Some((handler_ip, _)) = self.handlers_erro.last().copied() {
                        // Há um handler: pular para ele
                        self.frames[frame_idx].ip = handler_ip;
                        // Empilha o valor do erro (Nulo por enquanto)
                        self.pilha.push(Valor::Nulo);
                    } else {
                        // Não há handler: retorna erro
                        return Err(ErroExecucao::novo("Erro não tratado"));
                    }
                }
                Opcode::ChamadaNativa => {
                    let id = self.ler_byte(frame_idx)? as usize;
                    let num_args = self.ler_byte(frame_idx)? as usize;

                    // Argumentos já estão na pilha, empurrados pelo compilador.
                    let mut args = Vec::with_capacity(num_args);
                    for _ in 0..num_args {
                        args.push(self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?);
                    }
                    args.reverse();

                    if id == 0 {
                        // Built-in print.
                        let _ = print_nativa(args, false);
                    } else if id == 1 {
                        // Built-in println.
                        let _ = print_nativa(args, true);
                    } else if id == 2 {
                        // Built-in ler_linha.
                        let resultado = ler_linha_nativa();
                        self.pilha.push(resultado);
                    } else if id == 3 {
                        // Built-in string_para_inteiro.
                        if args.len() != 1 {
                            return Err(ErroExecucao::novo("string_para_inteiro espera 1 argumento"));
                        }
                        match &args[0] {
                            Valor::Texto(s) => match s.parse::<i64>() {
                                Ok(n) => self.pilha.push(Valor::Inteiro(n)),
                                Err(_) => self.pilha.push(Valor::Nulo),
                            },
                            _ => return Err(ErroExecucao::novo("string_para_inteiro espera uma string")),
                        }
                    } else if id == 4 {
                        // Built-in inteiro_para_string.
                        if args.len() != 1 {
                            return Err(ErroExecucao::novo("inteiro_para_string espera 1 argumento"));
                        }
                        match &args[0] {
                            Valor::Inteiro(n) => self.pilha.push(Valor::Texto(Rc::new(n.to_string()))),
                            _ => return Err(ErroExecucao::novo("inteiro_para_string espera um inteiro")),
                        }
                    } else if id == 5 {
                        // Built-in array_tamanho.
                        if args.len() != 1 {
                            return Err(ErroExecucao::novo("array_tamanho espera 1 argumento"));
                        }
                        match &args[0] {
                            Valor::Array(arr) => self.pilha.push(Valor::Inteiro(arr.len() as i64)),
                            _ => return Err(ErroExecucao::novo("array_tamanho espera um array")),
                        }
                    } else if id == 6 {
                        // Built-in array_empurrar(array, valor).
                        if args.len() != 2 {
                            return Err(ErroExecucao::novo("array_empurrar espera 2 argumentos"));
                        }
                        let valor = args.remove(1);
                        let mut array = args.remove(0);
                        match array {
                            Valor::Array(ref mut arr) => {
                                arr.push(valor);
                                self.pilha.push(Valor::Array(arr.clone()));
                            }
                            _ => return Err(ErroExecucao::novo("array_empurrar espera um array como primeiro argumento")),
                        }
                    } else {
                        return Err(ErroExecucao::novo(&format!(
                            "Função nativa desconhecida (id {})",
                            id
                        )));
                    }
                    // print e println deixam Unidade na pilha (resultado da expressão).
                    if id == 0 || id == 1 {
                        self.pilha.push(Valor::Unidade);
                    }
                }
                Opcode::ChamadaExterna => {
                    let indice = self.ler_byte(frame_idx)? as usize;
                    let num_args = self.ler_byte(frame_idx)? as usize;

                    let mut args = Vec::with_capacity(num_args);
                    for _ in 0..num_args {
                        args.push(self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?);
                    }
                    args.reverse();

                    let info = self.chunk.funcoes_externas.get(indice).cloned().ok_or_else(|| {
                        ErroExecucao::novo(&format!(
                            "Função externa de índice {} não registrada no chunk",
                            indice
                        ))
                    })?;

                    let resultado = self
                        .ffi
                        .chamar(&info, args)
                        .map_err(|e| ErroExecucao::novo(&e))?;
                    self.pilha.push(resultado);
                }
                Opcode::Fim => {
                    break;
                }
                // --- Arrays ---
                Opcode::CriarArray => {
                    let tamanho = self.ler_byte(frame_idx)? as usize;
                    let mut elementos = Vec::with_capacity(tamanho);
                    for _ in 0..tamanho {
                        elementos.push(self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?);
                    }
                    elementos.reverse();
                    self.pilha.push(Valor::Array(elementos));
                }
                Opcode::Indice => {
                    let indice = self.pilha_pop_numero()?;
                    let objeto = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    match objeto {
                        Valor::Array(arr) => {
                            if indice < 0 || indice >= arr.len() as i64 {
                                return Err(ErroExecucao::novo("Índice de array fora dos limites"));
                            }
                            self.pilha.push(arr[indice as usize].clone());
                        }
                        Valor::Texto(s) => {
                            if indice < 0 || indice >= s.len() as i64 {
                                return Err(ErroExecucao::novo("Índice de string fora dos limites"));
                            }
                            let c = s.as_bytes()[indice as usize] as char;
                            self.pilha.push(Valor::Caractere(c));
                        }
                        _ => return Err(ErroExecucao::novo("Indexação apenas em arrays e strings")),
                    }
                }
                Opcode::AtribuirIndice => {
                    let valor = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    let indice = self.pilha_pop_numero()?;
                    let mut objeto = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    match objeto {
                        Valor::Array(ref mut arr) => {
                            if indice < 0 || indice >= arr.len() as i64 {
                                return Err(ErroExecucao::novo("Índice de array fora dos limites"));
                            }
                            arr[indice as usize] = valor;
                            self.pilha.push(Valor::Unidade);
                        }
                        _ => return Err(ErroExecucao::novo("Atribuição por índice apenas em arrays")),
                    }
                }
                // --- Structs ---
                Opcode::CriarEstrutura => {
                    let n_campos = self.ler_byte(frame_idx)? as usize;
                    let mut campos = HashMap::new();
                    for _ in 0..n_campos {
                        let valor = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                        let nome = match self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))? {
                            Valor::Texto(s) => s.to_string(),
                            _ => return Err(ErroExecucao::novo("Nome de campo deve ser string")),
                        };
                        campos.insert(nome, valor);
                    }
                    self.pilha.push(Valor::Estrutura(campos));
                }
                Opcode::AcessoCampo => {
                    let campo = self.ler_byte(frame_idx)? as usize;
                    // O nome do campo está como índice na tabela de constantes (string)
                    let constante = self.chunk.constantes.get(campo).cloned()
                        .ok_or_else(|| ErroExecucao::novo("Constante de campo não encontrada"))?;
                    let nome_campo = match valor_da_constante(&constante) {
                        Valor::Texto(s) => s.to_string(),
                        _ => return Err(ErroExecucao::novo("Nome de campo inválido")),
                    };
                    let objeto = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    match objeto {
                        Valor::Estrutura(campos) => {
                            match campos.get(&nome_campo) {
                                Some(v) => self.pilha.push(v.clone()),
                                None => return Err(ErroExecucao::novo(&format!("Campo '{}' não encontrado", nome_campo))),
                            }
                        }
                        _ => return Err(ErroExecucao::novo("Acesso a campo apenas em structs")),
                    }
                }
                Opcode::AtribuirCampo => {
                    let valor = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    let campo = self.ler_byte(frame_idx)? as usize;
                    let constante = self.chunk.constantes.get(campo).cloned()
                        .ok_or_else(|| ErroExecucao::novo("Constante de campo não encontrada"))?;
                    let nome_campo = match valor_da_constante(&constante) {
                        Valor::Texto(s) => s.to_string(),
                        _ => return Err(ErroExecucao::novo("Nome de campo inválido")),
                    };
                    let mut objeto = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    match objeto {
                        Valor::Estrutura(ref mut campos) => {
                            campos.insert(nome_campo, valor);
                            self.pilha.push(Valor::Unidade);
                        }
                        _ => return Err(ErroExecucao::novo("Atribuição de campo apenas em structs")),
                    }
                }
                // Opcones realmente não implementados
                Opcode::CriarFechamento | Opcode::FecharUpvalue => {
                    return Err(ErroExecucao::novo(
                        &format!("Opcode {:?} não implementado na VM", opcode)
                    ));
                }
            }
        }

        Ok(())
    }

    /// Pula para a próxima corrotina disponível na fila.
    /// Se não houver nenhuma, termina o programa.
    fn proximo_frame_disponivel(&mut self) {
        self.frame_atual = None;
        if let Some(proximo) = self.fila_corrotinas.first() {
            let idx = *proximo;
            self.fila_corrotinas.remove(0);
            self.frame_atual = Some(idx);
        }
    }

    /// Desbloqueia uma corrotina esperando por um futuro concluído.
    fn desbloquear_por_futuro(&mut self, futuro_id: usize) {
        if let Some(futuro) = self.futuros.get(&futuro_id) {
            if let Some(bloqueado_idx) = futuro.corrotina_bloqueada {
                self.fila_corrotinas.push(bloqueado_idx);
            }
        }
    }

    /// Lê o próximo byte como operando.
    fn ler_byte(&mut self, frame_idx: usize) -> Result<u8, ErroExecucao> {
        let ip = self.frames[frame_idx].ip;
        self.frames[frame_idx].ip += 1;
        self.chunk.codigo.get(ip).cloned()
            .ok_or_else(|| ErroExecucao::novo("Operando esperado"))
    }

    /// Lê dois bytes como endereço de salto (little-endian).
    fn ler_endereço(&mut self, frame_idx: usize) -> Result<i16, ErroExecucao> {
        let baixo = self.ler_byte(frame_idx)? as i16;
        let alto = self.ler_byte(frame_idx)? as i16;
        Ok((baixo | (alto << 8)) as i16)
    }

    /// Obtém uma variável local, expandindo o vetor se necessário.
    fn obter_local(&self, frame_idx: usize, indice: usize) -> Result<Valor, ErroExecucao> {
        let locais = &self.frames[frame_idx].locais;
        if indice >= locais.len() {
            return Ok(Valor::Nulo);
        }
        Ok(locais[indice].clone())
    }

    /// Define uma variável local, expandindo o vetor se necessário.
    fn definir_local(&mut self, frame_idx: usize, indice: usize, valor: Valor) {
        let locais = &mut self.frames[frame_idx].locais;
        if indice >= locais.len() {
            locais.resize(indice + 1, Valor::Nulo);
        }
        locais[indice] = valor;
    }

    fn pilha_pop_numero(&mut self) -> Result<i64, ErroExecucao> {
        match self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))? {
            Valor::Inteiro(n) => Ok(n),
            _ => Err(ErroExecucao::novo("Esperado número inteiro na pilha")),
        }
    }

    fn pilha_pop_booleano(&mut self) -> Result<bool, ErroExecucao> {
        match self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))? {
            Valor::Booleano(b) => Ok(b),
            _ => Err(ErroExecucao::novo("Esperado booleano na pilha")),
        }
    }

    /// Retira um número (inteiro ou flutuante) do topo da pilha.
    fn pilha_pop_num(&mut self) -> Result<Numero, ErroExecucao> {
        match self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))? {
            Valor::Inteiro(n) => Ok(Numero::Int(n)),
            Valor::Flutuante(f) => Ok(Numero::Float(f)),
            _ => Err(ErroExecucao::novo("Esperado número na pilha")),
        }
    }
}

/// Operando numérico da VM: inteiro de 64 bits ou flutuante de 64 bits.
#[derive(Debug, Clone, Copy)]
enum Numero {
    Int(i64),
    Float(f64),
}

impl Numero {
    fn como_f64(self) -> f64 {
        match self {
            Numero::Int(n) => n as f64,
            Numero::Float(f) => f,
        }
    }

    fn somar(self, outro: Numero) -> Valor {
        match (self, outro) {
            (Numero::Int(a), Numero::Int(b)) => Valor::Inteiro(a.wrapping_add(b)),
            _ => Valor::Flutuante(self.como_f64() + outro.como_f64()),
        }
    }

    fn subtrair(self, outro: Numero) -> Valor {
        match (self, outro) {
            (Numero::Int(a), Numero::Int(b)) => Valor::Inteiro(a.wrapping_sub(b)),
            _ => Valor::Flutuante(self.como_f64() - outro.como_f64()),
        }
    }

    fn multiplicar(self, outro: Numero) -> Valor {
        match (self, outro) {
            (Numero::Int(a), Numero::Int(b)) => Valor::Inteiro(a.wrapping_mul(b)),
            _ => Valor::Flutuante(self.como_f64() * outro.como_f64()),
        }
    }

    fn dividir(self, outro: Numero) -> Valor {
        match (self, outro) {
            (Numero::Int(a), Numero::Int(b)) => Valor::Inteiro(a / b),
            _ => Valor::Flutuante(self.como_f64() / outro.como_f64()),
        }
    }

    fn resto(self, outro: Numero) -> Valor {
        match (self, outro) {
            (Numero::Int(a), Numero::Int(b)) => Valor::Inteiro(a % b),
            _ => Valor::Flutuante(self.como_f64() % outro.como_f64()),
        }
    }

    fn comparar(self, outro: Numero) -> Option<std::cmp::Ordering> {
        match (self, outro) {
            (Numero::Int(a), Numero::Int(b)) => Some(a.cmp(&b)),
            _ => self.como_f64().partial_cmp(&outro.como_f64()),
        }
    }
}

/// Formata um float de forma limpa, removendo ruído de representação binária.
/// Exemplos: 0.30000000000000004 -> "0.3", 5.140000000000001 -> "5.14"
fn formatar_float(f: f64) -> String {
    // Arredonda para 10 casas decimais e remove zeros à direita
    let arredondado = (f * 1e10).round() / 1e10;
    let s = format!("{}", arredondado);
    // Se tem ponto decimal, remove zeros à direita
    if s.contains('.') {
        let s = s.trim_end_matches('0');
        let s = s.trim_end_matches('.');
        s.to_string()
    } else {
        s
    }
}

/// Função nativa print/println (built-in ID 0 = print, 1 = println).
fn print_nativa(args: Vec<Valor>, nova_linha: bool) -> Valor {
    for arg in args {
        match arg {
            Valor::Inteiro(n) => print!("{}", n),
            Valor::Flutuante(f) => print!("{}", formatar_float(f)),
            Valor::Booleano(b) => print!("{}", b),
            Valor::Caractere(c) => print!("{}", c),
            Valor::Texto(s) => print!("{}", s),
            Valor::Nulo => print!("null"),
            Valor::Unidade => print!("()"),
            Valor::Array(_) => print!("array"),
            Valor::Estrutura(_) => print!("struct"),
            Valor::Funcao(_) => print!("funcao"),
            Valor::Canal(_) => print!("canal"),
            Valor::Futuro(_) => print!("futuro"),
        }
    }
    if nova_linha {
        println!();
    }
    Valor::Unidade
}

/// Função nativa ler_linha: lê uma linha do stdin e retorna como Texto.
fn ler_linha_nativa() -> Valor {
    let mut linha = String::new();
    match std::io::stdin().read_line(&mut linha) {
        Ok(_) => {
            // Remove o caractere de nova linha final, se presente.
            if linha.ends_with('\n') {
                linha.pop();
                if linha.ends_with('\r') {
                    linha.pop();
                }
            }
            Valor::Texto(Rc::new(linha))
        }
        Err(_) => Valor::Nulo,
    }
}

/// Converte uma constante do pool em um valor de runtime.
fn valor_da_constante(c: &ValorConstante) -> Valor {
    match c {
        ValorConstante::Inteiro(n) => Valor::Inteiro(*n),
        ValorConstante::Flutuante(f) => Valor::Flutuante(*f),
        ValorConstante::Booleano(b) => Valor::Booleano(*b),
        ValorConstante::Texto(s) => Valor::Texto(Rc::new(s.clone())),
        ValorConstante::Nulo => Valor::Nulo,
        ValorConstante::Unidade => Valor::Unidade,
    }
}

impl Opcode {
    fn from_byte(b: u8) -> Option<Opcode> {
        match b {
            0x01 => Some(Opcode::CarregarConstante),
            0x02 => Some(Opcode::CarregarLocal),
            0x03 => Some(Opcode::ArmazenarLocal),
            0x04 => Some(Opcode::CarregarGlobal),
            0x05 => Some(Opcode::ArmazenarGlobal),
            0x06 => Some(Opcode::Pop),
            0x07 => Some(Opcode::Dup),
            0x10 => Some(Opcode::Adicionar),
            0x11 => Some(Opcode::Subtrair),
            0x12 => Some(Opcode::Multiplicar),
            0x13 => Some(Opcode::Dividir),
            0x14 => Some(Opcode::Resto),
            0x15 => Some(Opcode::Negar),
            0x16 => Some(Opcode::Nao),
            0x17 => Some(Opcode::E),
            0x18 => Some(Opcode::Ou),
            0x19 => Some(Opcode::Igual),
            0x1A => Some(Opcode::Diferente),
            0x1B => Some(Opcode::Menor),
            0x1C => Some(Opcode::Maior),
            0x1D => Some(Opcode::MenorOuIgual),
            0x1E => Some(Opcode::MaiorOuIgual),
            0x20 => Some(Opcode::Pulo),
            0x21 => Some(Opcode::PuloSeFalso),
            0x22 => Some(Opcode::ChamarFuncao),
            0x23 => Some(Opcode::RetornarFuncao),
            0x30 => Some(Opcode::CriarArray),
            0x31 => Some(Opcode::Indice),
            0x32 => Some(Opcode::AtribuirIndice),
            0x33 => Some(Opcode::CriarEstrutura),
            0x34 => Some(Opcode::AcessoCampo),
            0x35 => Some(Opcode::AtribuirCampo),
            0x40 => Some(Opcode::CriarFechamento),
            0x41 => Some(Opcode::FecharUpvalue),
            0x50 => Some(Opcode::CanalNovo),
            0x51 => Some(Opcode::CanalEnviar),
            0x52 => Some(Opcode::CanalReceber),
            0x60 => Some(Opcode::CriarFuturo),
            0x61 => Some(Opcode::Suspender),
            0x62 => Some(Opcode::Resumir),
            0x70 => Some(Opcode::Tentar),
            0x71 => Some(Opcode::Tratar),
            0x72 => Some(Opcode::PropagarErro),
            0x80 => Some(Opcode::ChamadaNativa),
            0x81 => Some(Opcode::ChamadaExterna),
            0xFF => Some(Opcode::Fim),
            _ => None,
        }
    }
}
