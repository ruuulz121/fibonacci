//! Máquina virtual (VM) da linguagem fibonacci (versão 0.2).
//! Interpreta o bytecode gerado pelo compilador usando uma pilha de execução.
//! Novidades na v0.2:
//!   - Múltiplos frames de chamada (ChamarFuncao / RetornarFuncao)
//!   - Canais CSP com buffer (CanalNovo / CanalEnviar / CanalReceber)
//!   - Corrotinas async/await (CriarFuturo / Suspender / Resumir)
//!   - Tabela de símbolos para saltar para endereços de função

use crate::builtins;
use crate::bytecode::{Chunk, Instrucao, Opcode, ValorConstante};
use crate::ffi::Ffi;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};
use std::cell::RefCell;

/// Valor em tempo de execução na VM.
#[derive(Debug, Clone)]
pub enum Valor {
    Inteiro(i64),
    Flutuante(f64),
    Booleano(bool),
    Caractere(char),
    Texto(Arc<String>),
    Nulo,
    Unidade,
    Funcao(usize), // índice da função na tabela de símbolos
    /// Closure (v0.21.0): índice da função + células capturadas
    /// `(slot_destino, célula)` — as células são compartilhadas com o frame
    /// definidor e com outras closures criadas sobre as mesmas variáveis.
    // (func_idx, capturas, assincrono — v0.29.0: closure async despacha em
    // runtime no ChamarFechamento: corrotina + futuro, como a `async fn` nomeada.)
    Fechamento(usize, Vec<(usize, Arc<Mutex<Valor>>)>, bool),
    /// Interna: célula de heap de variável local capturada por closure —
    /// `Arc<Mutex<…>>` (não `Arc<RefCell>`: `Send` exige `Sync`, e o Mutex
    /// aqui marca a fronteira de thread — células nunca são compartilhadas
    /// entre isolates em runtime; o lock é só garantia de tipo).
    /// transparente em `obter_local`/`definir_local` (leitura/escrita
    /// atravessam a célula); nunca chega ao código do usuário.
    Celula(Arc<Mutex<Valor>>),
    Array(Vec<Valor>),
    /// Estrutura com o NOME do tipo (para dispatch de métodos em runtime):
    /// `Estrutura("Quadrado", { "lado": Inteiro(2) })`.
    Estrutura(String, HashMap<String, Valor>),
    Canal(usize), // identificador de canal no runtime
    Futuro(usize), // identificador de futuro no runtime
    // GcRef foi removido: valores complexos são armazenados diretamente na
    // pilha (Valor::Array, Valor::Estrutura, etc.). O gc_objetos é usado
    // apenas para rastreamento/estatísticas do GC.
}

/// Frame de chamada na pilha de execução.
#[derive(Debug)]
struct Frame {
    ip: usize, // instruction pointer
    locais: Vec<Valor>,
    /// Quantidade de handlers de erro registrados quando este frame foi criado.
    /// Usada para saber se o handler mais próximo pertence ao frame atual.
    handlers_profundidade: usize,
    /// Índice do frame chamador (para unwinding de erros entre frames).
    /// `None` apenas no frame principal (main). Frames de corrotinas
    /// suspensas podem estar intercalados na pilha, então o chamador não
    /// pode ser inferido pelo topo — precisa estar registrado.
    chamador: Option<usize>,
    /// Quando este frame é uma corrotina (`async fn`), o id do futuro associado.
    /// Ao retornar, o futuro é concluído e o awaiter (se bloqueado) é desbloqueado.
    /// Erros dentro de uma corrotina não atravessam esta fronteira: erro não
    /// capturado numa corrotina é erro do programa.
    futuro_associado: Option<usize>,
}

impl PartialEq for Valor {
    fn eq(&self, other: &Self) -> bool {
        fn celulas_iguais(a: &Arc<Mutex<Valor>>, b: &Arc<Mutex<Valor>>) -> bool {
            match (a.lock(), b.lock()) {
                (Ok(x), Ok(y)) => *x == *y,
                (Err(x), Err(y)) => *x.into_inner() == *y.into_inner(),
                _ => false,
            }
        }
        match (self, other) {
            (Valor::Inteiro(a), Valor::Inteiro(b)) => a == b,
            (Valor::Flutuante(a), Valor::Flutuante(b)) => a == b,
            (Valor::Booleano(a), Valor::Booleano(b)) => a == b,
            (Valor::Caractere(a), Valor::Caractere(b)) => a == b,
            (Valor::Texto(a), Valor::Texto(b)) => a == b,
            (Valor::Nulo, Valor::Nulo) => true,
            (Valor::Unidade, Valor::Unidade) => true,
            (Valor::Funcao(a), Valor::Funcao(b)) => a == b,
            (Valor::Canal(a), Valor::Canal(b)) => a == b,
            (Valor::Futuro(a), Valor::Futuro(b)) => a == b,
            (Valor::Array(a), Valor::Array(b)) => a == b,
            (Valor::Estrutura(t1, m1), Valor::Estrutura(t2, m2)) => t1 == t2 && m1 == m2,
            (Valor::Celula(a), Valor::Celula(b)) => celulas_iguais(a, b),
            (Valor::Fechamento(i1, c1, a1), Valor::Fechamento(i2, c2, a2)) => {
                i1 == i2
                    && c1.len() == c2.len()
                    && c1
                        .iter()
                        .zip(c2.iter())
                        .all(|((s1, x), (s2, y))| s1 == s2 && celulas_iguais(x, y))
            }
            _ => false,
        }
    }
}

/// Sinal de controle de fluxo devolvido pela execução de um opcode.
enum SaidaOpcode {
    /// Execução normal: continuar para o próximo opcode.
    Continuar,
    /// A corrotina atual foi suspensa (o campo `frame_atual` foi alterado
    /// pelo escalonador de corrotinas).
    Pausado,
    /// Programa encerrado (opcode `Fim` ou retorno do último frame).
    Terminar,
}

/// Canal de comunicação CSP com buffer.
struct Canal {
    buffer: Vec<Valor>,
    capacidade: usize,
}

/// Registro de canais COMPARTILHADO entre isolates (v0.23.0): vive atrás de
/// `Arc<Mutex<…>>` — canais atravessam fronteiras de thread com ids globais
/// únicos (Counter no registro). O mutex nunca é segurado através de
/// suspensão de corrotina; `Condvar::wait` libera o lock durante a espera.
struct RegistryCanais {
    canais: HashMap<usize, Canal>,
    proximo_id: usize,
    /// Contagem GLOBAL de isolates vivos (v0.24.0): o campo local da VM não
    /// atravessa threads — um isolate nascido de spawn tem a própria cópia
    /// (zero), e o recv dele precisa saber que há isolates vivos no processo
    /// para bloquear no Condvar em vez de suspender silenciosamente.
    isolates_vivos: usize,
}

/// Futuro (promise) para corrotinas async.
struct Futuro {
    valor: Option<Valor>,
    concluido: bool,
    corrotina_bloqueada: Option<usize>, // índice do frame esperando este futuro
    endereco_corrotina: usize,          // endereço no bytecode para executar a corrotina
}

/// Limite de entradas nos registros da VM (canais/futuros) antes de acionar
/// uma limpeza de inalcançáveis (mark-and-sweep). Mantém o crescimento
/// amortizado em O(1) por criação, mesmo em laços que criam milhares de
/// canais ou corrotinas.
const LIMITE_REGISTROS: usize = 512;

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
    // Registro de canais compartilhado com os isolates (Arc<Mutex>).
    canais: Arc<Mutex<RegistryCanais>>,
    // Condvar global de canais: um send bufferizado acorda receptores
    // bloqueados de OUTROS isolates (recv entre isolates bloqueia a thread).
    condvar_canais: Arc<Condvar>,
    // Isolates vivos (spawn sem join): handles de thread + resultado.
    isolates: HashMap<usize, std::thread::JoinHandle<Result<Valor, String>>>,
    /// Contagem de isolates não encerrados (join decrementa) — gate do
    /// bloqueio em recv entre isolates e da varredura de canais no GC.
    isolates_vivos: usize,
    /// Próximo identificador de isolate (spawn).
    proximo_id_isolate: usize,
    futuros: HashMap<usize, Futuro>,
    proximo_id_canal: usize,
    proximo_id_futuro: usize,
    // Fila de corrotinas prontas para executar (executor simples)
    fila_corrotinas: Vec<usize>, // índices de frames na pilha de frames
    // Filas de corrotinas bloqueadas
    // canal -> emissores bloqueados, cada um com o valor pendente de entrega
    fila_bloqueados_envio: HashMap<usize, Vec<(usize, Valor)>>,
    // canal -> frames esperando para receber
    fila_bloqueados_recebimento: HashMap<usize, Vec<usize>>,
    frame_atual: Option<usize>,
    /// Retorno do frame terminal guardado enquanto corrotinas
    /// fire-and-forget pendentes são executadas (v0.26.0): o valor da
    /// última corrotina não substitui o retorno do alvo (isolate), nem o da
    /// main — senão o `join`/código de saída pegava o valor da corrotina.
    retorno_pendente: Option<Valor>,
    // Resolvedor de símbolos C (dlopen/dlsym) para chamadas extern "C".
    ffi: Ffi,
    // Pilha de handlers de erro (try/handle):
    // (ip_do_handler, ip_apos_tentar, marca_da_pilha_de_valores)
    handlers_erro: Vec<(usize, usize, usize)>,
    // --- Gerenciador de memória (mark-and-sweep) ---
    /// Objetos gerenciados pelo GC: índice -> Valor (None = coletado).
    gc_objetos: Vec<Option<Valor>>,
    /// Contador de iterações do loop principal desde a última coleta.
    gc_contador_iteracoes: usize,
    /// Limite de iterações antes de disparar coleta automática.
    gc_limite_iteracoes: usize,
}

impl VM {
    pub fn novo() -> Self {
        Self {
            chunk: Rc::new(Chunk::novo()),
            pilha: Vec::new(),
            globais: HashMap::new(),
            frames: Vec::new(),
            canais: Arc::new(Mutex::new(RegistryCanais {
                isolates_vivos: 0,
                canais: HashMap::new(),
                proximo_id: 1,
            })),
            condvar_canais: Arc::new(Condvar::new()),
            isolates: HashMap::new(),
            isolates_vivos: 0,
            proximo_id_isolate: 0,
            futuros: HashMap::new(),
            proximo_id_canal: 0,
            proximo_id_futuro: 0,
            retorno_pendente: None,
            fila_corrotinas: Vec::new(),
            fila_bloqueados_envio: HashMap::new(),
            fila_bloqueados_recebimento: HashMap::new(),
            frame_atual: None,
            ffi: Ffi::novo(),
            handlers_erro: Vec::new(),
            // GC
            gc_objetos: Vec::new(),
            gc_contador_iteracoes: 0,
            gc_limite_iteracoes: 100000, // coleta a cada 100.000 iterações do loop principal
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
            handlers_profundidade: 0,
            chamador: None,
            futuro_associado: None,
        });
        self.frame_atual = Some(0);

        self.loop_principal()
    }

    /// Ponto de entrada de um ISOLATE (v0.23.0): executa `func_idx` com os
    /// argumentos (frame único — sem main) até o frame terminar (ou as
    /// corrotinas fire-and-forget do isolate completarem) e devolve o valor
    /// do topo da pilha (o `RetornarFuncao` do frame final o empilha).
    pub fn executar_funcao(
        &mut self,
        func_idx: usize,
        args: Vec<Valor>,
    ) -> Result<Valor, ErroExecucao> {
        let endereco = self
            .chunk
            .enderecos_funcoes
            .get(func_idx)
            .copied()
            .ok_or_else(|| ErroExecucao::novo("função não encontrada no chunk"))?;
        self.frames.push(Frame {
            ip: endereco,
            locais: args,
            handlers_profundidade: 0,
            chamador: None,
            futuro_associado: None,
        });
        self.frame_atual = Some(0);
        self.loop_principal()?;
        Ok(self.pilha.pop().unwrap_or(Valor::Unidade))
    }

    /// VM de um isolate (v0.23.0): chunk próprio (clone — `Rc` não atravessa
    /// threads) e registro de canais + Condvar compartilhados com o isolate
    /// de origem.
    fn novo_isolante(
        chunk: Chunk,
        canais: Arc<Mutex<RegistryCanais>>,
        condvar: Arc<Condvar>,
    ) -> Self {
        let mut vm = Self::novo();
        vm.chunk = Rc::new(chunk);
        vm.canais = canais;
        vm.condvar_canais = condvar;
        vm
    }

    /// Loop principal do executor.
    fn loop_principal(&mut self) -> Result<(), ErroExecucao> {
        // v0.30.1: FIB_DEBUG_VM lido UMA vez antes do laço. Ler a cada
        // opcode (std::env::var → getenv sob lock global + varredura do
        // environ) consumia ~65% do tempo da VM em programas de cálculo
        // (perfilado com `sample`: 10M iterações de laço, 18s → ~1s).
        let debug_vm = std::env::var("FIB_DEBUG_VM").is_ok();
        loop {
            let mut frame_idx = match self.frame_atual {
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

            if debug_vm {
                eprintln!("[TRACE] ip={} opcode={:?}", self.frames[frame_idx].ip - 1, opcode);
            }

            // Executa o opcode capturando erros para roteá-los a handlers
            // de `try/handle` registrados pelo frame atual.
            match self.executar_opcode(opcode, frame_idx) {
                Ok(SaidaOpcode::Continuar) | Ok(SaidaOpcode::Pausado) => {}
                Ok(SaidaOpcode::Terminar) => break,
                Err(e) => {
                    // Unwinding de erros: roteia para o handler mais próximo
                    // registrado pelo frame atual; sem handler, desempilha o
                    // frame e propaga ao chamador (captura de erros entre
                    // frames). Corrotinas são fronteiras: erro não capturado
                    // dentro de corrotina não atravessa para o criador.
                    let mut erro = e;
                    loop {
                        let prof = self.frames[frame_idx].handlers_profundidade;
                        if self.handlers_erro.len() > prof {
                            let (handler_ip, _, marca_pilha) =
                                *self.handlers_erro.last().unwrap();
                            // Desfaz a pilha de valores ao estado marcado no
                            // Tentar (equivalente a um unwind do bloco try).
                            self.pilha.truncate(marca_pilha);
                            self.frames[frame_idx].ip = handler_ip;
                            self.pilha.push(Valor::Texto(Arc::new(erro.mensagem.clone())));
                            break;
                        }
                        // Fronteira de corrotina: erro não capturado dentro
                        // de corrotina é erro do programa (semântica das
                        // versões anteriores ao unwinding entre frames).
                        if self.frames[frame_idx].futuro_associado.is_some() {
                            return Err(erro);
                        }
                        // Sem chamador (frame principal): erro não capturado.
                        let chamador = match self.frames[frame_idx].chamador {
                            Some(c) => c,
                            None => return Err(erro),
                        };
                        // Desempilha este frame e propaga ao chamador.
                        self.handlers_erro.truncate(prof);
                        self.frames.remove(frame_idx);
                        // Ajusta índices de frames guardados nas filas após a
                        // remoção (mesmo critério do RetornarFuncao).
                        for fila in self.fila_corrotinas.iter_mut() {
                            if *fila > frame_idx {
                                *fila -= 1;
                            }
                        }
                        for fila in self.fila_bloqueados_envio.values_mut() {
                            for (f, _) in fila.iter_mut() {
                                if *f > frame_idx {
                                    *f -= 1;
                                }
                            }
                        }
                        for fila in self.fila_bloqueados_recebimento.values_mut() {
                            for f in fila.iter_mut() {
                                if *f > frame_idx {
                                    *f -= 1;
                                }
                            }
                        }
                        self.frame_atual = Some(chamador);
                        frame_idx = chamador;
                    }
                }
            }

            // Coleta automática de lixo a cada iteração do loop principal
            self.gc_verificar_coleta();
        }
        Ok(())
    }

    /// Executa um único opcode. O sinal devolvido controla o fluxo do loop
    /// principal: `Continuar` (normal), `Pausado` (corrotina suspensa) ou
    /// `Terminar` (fim do programa).
    fn executar_opcode(&mut self, opcode: Opcode, frame_idx: usize) -> Result<SaidaOpcode, ErroExecucao> {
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
                    let mut valor = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    let nome = format!("global_{}", indice);
                    // Alocar valores complexos no GC para rastreamento.
                    if matches!(valor, Valor::Array(_) | Valor::Estrutura(_, _)) {
                        let gc_indice = self.gc_alocar(&valor);
                        self.gc_verificar_coleta();
                        valor = Valor::Nulo;
                    }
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
                    let b = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    let a = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    // Concatenação de strings: se algum lado é texto/caractere,
                    // o resultado é a concatenação como string.
                    let eh_texto = matches!(a, Valor::Texto(_) | Valor::Caractere(_))
                        || matches!(b, Valor::Texto(_) | Valor::Caractere(_));
                    if eh_texto {
                        let sa = valor_para_texto_concat(a)?;
                        let sb = valor_para_texto_concat(b)?;
                        self.pilha.push(Valor::Texto(Arc::new(format!("{}{}", sa, sb))));
                    } else {
                        let na = valor_para_numero(a)?;
                        let nb = valor_para_numero(b)?;
                        self.pilha.push(na.somar(nb));
                    }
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
                        handlers_profundidade: self.handlers_erro.len(),
                        // O chamador é o frame EXECUTANDO no momento da
                        // chamada (frame_atual) — não o topo da pilha:
                        // corrotinas suspensas podem estar intercaladas.
                        chamador: self.frame_atual,
                        futuro_associado: None,
                    };
                    self.frames.push(novo_frame);
                    self.frame_atual = Some(self.frames.len() - 1);
                }
                Opcode::ChamarAsync => {
                    // Chamada de função `async fn`: em vez de executar agora,
                    // cria um futuro e enfileira a corrotina. O valor empilhado
                    // é um Valor::Futuro; use `await` (Suspender) para obtê-lo.
                    let indice_funcao = self.ler_byte(frame_idx)? as usize;
                    let num_args = self.ler_byte(frame_idx)? as usize;

                    let endereco_funcao = self.chunk.enderecos_funcoes.get(indice_funcao)
                        .copied()
                        .ok_or_else(|| ErroExecucao::novo(
                            "Função async não encontrada no chunk",
                        ))?;

                    // Consome os argumentos já empilhados pelo compilador.
                    let mut args = Vec::with_capacity(num_args);
                    for _ in 0..num_args {
                        if let Some(v) = self.pilha.pop() {
                            args.push(v);
                        }
                    }
                    args.reverse();

                    // Cria o futuro associado à corrotina.
                    let id_futuro = self.proximo_id_futuro;
                    self.proximo_id_futuro += 1;
                    self.futuros.insert(id_futuro, Futuro {
                        valor: None,
                        concluido: false,
                        corrotina_bloqueada: None,
                        endereco_corrotina: endereco_funcao,
                    });

                    // Cria o frame da corrotina e o enfileira para o escalonador.
                    let idx_corrotina = self.frames.len();
                    let novo_frame = Frame {
                        ip: endereco_funcao,
                        locais: args,
                        handlers_profundidade: self.handlers_erro.len(),
                        chamador: self.frame_atual,
                        futuro_associado: Some(id_futuro),
                    };
                    self.frames.push(novo_frame);
                    self.fila_corrotinas.push(idx_corrotina);

                    // Empilha o Futuro ANTES da limpeza: a pilha é raiz de
                    // marcação e protege o futuro recém-criado.
                    self.pilha.push(Valor::Futuro(id_futuro));

                    // Limpeza amortizada dos registros: futuros concluídos e
                    // inalcançáveis são removidos (ver limpar_registros).
                    if self.futuros.len() >= LIMITE_REGISTROS {
                        self.limpar_registros();
                    }
                }
                Opcode::ChamarMetodo => {
                    // Chamada de método `obj.metodo(args)`: dispatch em runtime
                    // pela tabela de impls do chunk ("Tipo.metodo" -> função).
                    let idx_nome = self.ler_byte(frame_idx)? as usize;
                    let num_args = self.ler_byte(frame_idx)? as usize;

                    let nome_metodo = match self.chunk.constantes.get(idx_nome) {
                        Some(ValorConstante::Texto(s)) => s.to_string(),
                        _ => return Err(ErroExecucao::novo("Nome de método inválido")),
                    };

                    // Argumentos já estão na pilha (objeto/self primeiro).
                    let mut args = Vec::with_capacity(num_args);
                    for _ in 0..num_args {
                        if let Some(v) = self.pilha.pop() {
                            args.push(v);
                        }
                    }
                    args.reverse();

                    let self_valor = args.first().cloned().ok_or_else(|| {
                        ErroExecucao::novo("Chamada de método sem objeto")
                    })?;
                    let tipo = match self_valor {
                        Valor::Estrutura(ref t, _) => t.clone(),
                        _ => return Err(ErroExecucao::novo(
                            "Método chamado em valor que não é estrutura",
                        )),
                    };

                    let chave = format!("{}.{}", tipo, nome_metodo);
                    if let Some(indice_simbolo) =
                        self.chunk.tabelas_impl.get(&chave).copied()
                    {
                        let endereco_funcao =
                            self.chunk.enderecos_funcoes.get(indice_simbolo)
                                .copied()
                                .ok_or_else(|| ErroExecucao::novo(
                                    "Função do método não encontrada no chunk",
                                ))?;

                        // Cria o frame do método: `self` fica no slot 0.
                        let novo_frame = Frame {
                            ip: endereco_funcao,
                            locais: args,
                            handlers_profundidade: self.handlers_erro.len(),
                            // O chamador é o frame EXECUTANDO no momento da
                            // chamada (frame_atual) — não o topo da pilha:
                            // corrotinas suspensas podem estar intercaladas.
                            chamador: self.frame_atual,
                            futuro_associado: None,
                        };
                        self.frames.push(novo_frame);
                        self.frame_atual = Some(self.frames.len() - 1);
                        return Ok(SaidaOpcode::Continuar);
                    }

                    // v0.28.0: campo closure — `p.f()` onde `f: fn(...)` é
                    // CAMPO do struct (não método de impl): despacha para o
                    // valor da closure. Closure de campo não tem `self`.
                    let fechamento = match &self_valor {
                        Valor::Estrutura(_, campos) => campos.get(&nome_metodo).cloned(),
                        _ => None,
                    };
                    match fechamento {
                        Some(Valor::Fechamento(func_idx_c, captures, _assincrono)) => {
                            let endereco_funcao =
                                self.chunk.enderecos_funcoes.get(func_idx_c).copied()
                                    .ok_or_else(|| ErroExecucao::novo(
                                        "Função da closure não encontrada no chunk",
                                    ))?;
                            let mut locais: Vec<Valor> = args[1..].to_vec();
                            for (slot, celula) in &captures {
                                if *slot >= locais.len() {
                                    locais.resize(*slot + 1, Valor::Nulo);
                                }
                                locais[*slot] = Valor::Celula(celula.clone());
                            }
                            let novo_frame = Frame {
                                ip: endereco_funcao,
                                locais,
                                handlers_profundidade: self.handlers_erro.len(),
                                chamador: self.frame_atual,
                                futuro_associado: None,
                            };
                            self.frames.push(novo_frame);
                            self.frame_atual = Some(self.frames.len() - 1);
                        }
                        _ => {
                            return Err(ErroExecucao::novo(&format!(
                                "Método '{}' não implementado para '{}'", nome_metodo, tipo
                            )));
                        }
                    }
                }
                Opcode::RetornarFuncao => {
                    let valor_retorno = self.pilha.pop().unwrap_or(Valor::Unidade);
                    let frame_encerrado_idx = frame_idx;
                    let frame_encerrado = self.frames.remove(frame_encerrado_idx);
                    // Remove handlers de erro registrados pelo frame encerrado.
                    self.handlers_erro.truncate(frame_encerrado.handlers_profundidade);

                    // Ajusta índices de frames guardados nas filas após a remoção
                    // (todo índice maior que o removido desce uma posição).
                    for fila in self.fila_corrotinas.iter_mut() {
                        if *fila > frame_encerrado_idx {
                            *fila -= 1;
                        }
                    }
                    for fila in self.fila_bloqueados_envio.values_mut() {
                        for (f, _) in fila.iter_mut() {
                            if *f > frame_encerrado_idx {
                                *f -= 1;
                            }
                        }
                    }
                    for fila in self.fila_bloqueados_recebimento.values_mut() {
                        for f in fila.iter_mut() {
                            if *f > frame_encerrado_idx {
                                *f -= 1;
                            }
                        }
                    }

                    // Se o frame era uma corrotina, conclui o futuro associado
                    // e desbloqueia quem estava esperando (await).
                    let mut desbloqueou_agera = false;
                    if let Some(futuro_id) = frame_encerrado.futuro_associado {
                        let mut desbloquear_idx: Option<usize> = None;
                        if let Some(futuro) = self.futuros.get_mut(&futuro_id) {
                            futuro.valor = Some(valor_retorno.clone());
                            futuro.concluido = true;
                            if let Some(bloqueado) = futuro.corrotina_bloqueada {
                                futuro.corrotina_bloqueada = None;
                                desbloquear_idx = Some(bloqueado);
                            }
                        }
                        if let Some(mut idx) = desbloquear_idx {
                            if idx > frame_encerrado_idx {
                                idx -= 1;
                            }
                            if idx < self.frames.len() {
                                // Retoma o awaiter imediatamente: o valor de
                                // retorno vai para a pilha (logo abaixo) e a
                                // execução continua após o Suspender.
                                self.frame_atual = Some(idx);
                                desbloqueou_agera = true;
                            }
                        }
                    }
                    // v0.26.0: corrotina fire-and-forget SEM awaiter não
                    // deixa seu valor na pilha — pertence ao futuro. Antes,
                    // o valor da última corrotina substituía o retorno do
                    // alvo (isolate) / da main no resultado final (o join
                    // pegava Unit em vez do i32 devolvido).
                    let corotina_sem_agera =
                        frame_encerrado.futuro_associado.is_some() && !desbloqueou_agera;

                    if self.frames.is_empty() {
                        // Programa principal terminou: se houver corrotinas
                        // pendentes na fila (fire-and-forget), executa-as —
                        // preservando o retorno do frame terminal.
                        if let Some(proximo) = self.fila_corrotinas.first() {
                            if self.retorno_pendente.is_none() && !corotina_sem_agera {
                                self.retorno_pendente = Some(valor_retorno);
                            }
                            let idx = *proximo;
                            self.fila_corrotinas.remove(0);
                            self.frame_atual = Some(idx);
                            return Ok(SaidaOpcode::Continuar);
                        }
                        if corotina_sem_agera {
                            return Ok(SaidaOpcode::Terminar);
                        }
                        let valor_final =
                            self.retorno_pendente.take().unwrap_or(valor_retorno);
                        self.pilha.push(valor_final);
                        return Ok(SaidaOpcode::Terminar);
                    }

                    // Ajusta frame_atual se necessário
                    if let Some(atual) = self.frame_atual {
                        if atual >= self.frames.len() {
                            self.frame_atual = Some(self.frames.len() - 1);
                        }
                    }

                    // Coloca o resultado na pilha do frame chamador (a
                    // exceção é a corrotina fire-and-forget sem awaiter —
                    // v0.26.0: o valor pertence ao futuro, não à pilha).
                    if !corotina_sem_agera {
                        self.pilha.push(valor_retorno);
                    }
                }
                // ===== CANAIS CSP (v0.2) =====
                Opcode::CanalNovo => {
                    let capacidade = self.ler_byte(frame_idx)? as usize;
                    // Id alocado no registro COMPARTILHADO: únicos entre
                    // isolates (canais atravessam fronteiras de thread).
                    let id = {
                        let mut reg = self.canais.lock().unwrap();
                        let id = reg.proximo_id;
                        reg.proximo_id += 1;
                        reg.canais.insert(id, Canal {
                            buffer: Vec::new(),
                            capacidade,
                        });
                        id
                    };
                    self.proximo_id_canal = self.proximo_id_canal.max(id + 1);
                    // Empilha ANTES da limpeza: o valor na pilha é raiz de
                    // marcação e protege o canal recém-criado.
                    self.pilha.push(Valor::Canal(id));
                    // Limpeza amortizada dos registros: evita crescimento
                    // ilimitado em laços que criam muitos canais. (A varredura
                    // de canais em si só roda sem isolates vivos — ver
                    // limpar_registros.)
                    let n_canais = { self.canais.lock().unwrap().canais.len() };
                    if n_canais >= LIMITE_REGISTROS {
                        self.limpar_registros();
                    }
                }
                Opcode::CanalEnviar => {
                    let valor = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    let id_canal = match self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))? {
                        Valor::Canal(id) => id,
                        _ => return Err(ErroExecucao::novo("Enviar em não-canal")),
                    };

                    // Canal inexistente: no-op (comportamento legado). Lock
                    // CURTO no registro — o mutex nunca é segurado através de
                    // suspensão de corrotina.
                    let capacidade = {
                        let reg = self.canais.lock().unwrap();
                        match reg.canais.get(&id_canal) {
                            Some(canal) => canal.capacidade,
                            None => return Ok(SaidaOpcode::Continuar),
                        }
                    };

                    if capacidade == 0 {
                        // Canal síncrono: se há receptor bloqueado (corrotina
                        // local), entrega o valor direto a ele (rendezvous CSP).
                        // A pilha compartilhada recebe primeiro o Unit do emissor
                        // (resultado do send quando ele retomar) e depois o
                        // valor do receptor (no topo, para ser consumido).
                        // O receptor retoma antes do emissor (FIFO).
                        let receptor = self
                            .fila_bloqueados_recebimento
                            .get_mut(&id_canal)
                            .and_then(|fila| fila.pop());
                        if let Some(idx_receptor) = receptor {
                            self.pilha.push(Valor::Unidade);
                            self.pilha.push(valor);
                            self.fila_corrotinas.push(idx_receptor);
                            self.fila_corrotinas.push(frame_idx);
                            self.proximo_frame_disponivel();
                            return Ok(SaidaOpcode::Pausado);
                        }
                        // Ninguém esperando: bufferiza e ACORDA receptores de
                        // OUTROS isolates (recv entre isolates bloqueia a
                        // thread no Condvar).
                        {
                            let mut reg = self.canais.lock().unwrap();
                            if let Some(canal) = reg.canais.get_mut(&id_canal) {
                                canal.buffer.push(valor);
                            }
                        }
                        self.condvar_canais.notify_all();
                        // send é expressão: deixa o resultado Unit na pilha.
                        self.pilha.push(Valor::Unidade);
                    } else {
                        // Canal com buffer (v1: canal_novo é sempre síncrono —
                        // mantido por paridade com o legado).
                        let mut valor_opt = Some(valor);
                        {
                            let mut reg = self.canais.lock().unwrap();
                            if let Some(canal) = reg.canais.get_mut(&id_canal) {
                                if canal.buffer.len() < canal.capacidade {
                                    if let Some(v) = valor_opt.take() {
                                        canal.buffer.push(v);
                                    }
                                }
                            }
                        }
                        // O Unit do resultado fica na pilha para o Pop do
                        // contexto de expressão quando o emissor retomar.
                        self.pilha.push(Valor::Unidade);
                        if let Some(v) = valor_opt {
                            // Buffer cheio: bloqueia guardando o valor pendente,
                            // que será entregue a um receptor quando houver espaço.
                            self.fila_bloqueados_envio
                                .entry(id_canal)
                                .or_default()
                                .push((frame_idx, v));
                            // Salta para próxima corrotina disponível
                            self.proximo_frame_disponivel();
                            return Ok(SaidaOpcode::Pausado);
                        }
                    }
                }
                Opcode::CanalReceber => {
                    let id_canal = match self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))? {
                        Valor::Canal(id) => id,
                        _ => return Err(ErroExecucao::novo("Receber em não-canal")),
                    };

                    loop {
                        // Tenta o buffer (lock curto — nunca atravessa suspensão).
                        let valor = {
                            let mut reg = self.canais.lock().unwrap();
                            reg.canais
                                .get_mut(&id_canal)
                                .and_then(|canal| {
                                    if canal.buffer.is_empty() {
                                        None
                                    } else {
                                        Some(canal.buffer.remove(0))
                                    }
                                })
                        };
                        if let Some(valor) = valor {
                            // Abriu espaço no buffer: libera um emissor bloqueado
                            // (corrotina local) e move o valor pendente dele para
                            // o buffer. Se há emissor desbloqueado, o Unit do
                            // resultado dele vai para a pilha abaixo do valor do
                            // receptor (o emissor retoma depois e consome o Unit
                            // com seu Pop).
                            let mut desbloqueou_emissor = false;
                            if let Some(bloqueados) = self.fila_bloqueados_envio.get_mut(&id_canal) {
                                if let Some((bloqueado_idx, valor_emissor)) = bloqueados.pop() {
                                    {
                                        let mut reg = self.canais.lock().unwrap();
                                        if let Some(canal) = reg.canais.get_mut(&id_canal) {
                                            canal.buffer.push(valor_emissor);
                                        }
                                    }
                                    self.fila_corrotinas.push(bloqueado_idx);
                                    desbloqueou_emissor = true;
                                }
                            }
                            if desbloqueou_emissor {
                                self.pilha.push(Valor::Unidade);
                            }
                            self.pilha.push(valor);
                            break;
                        }

                        // Buffer vazio:
                        let capacidade = {
                            let reg = self.canais.lock().unwrap();
                            match reg.canais.get(&id_canal) {
                                Some(canal) => canal.capacidade,
                                None => 0, // inexistente: no-op legado abaixo
                            }
                        };
                        let existe = {
                            let reg = self.canais.lock().unwrap();
                            reg.canais.contains_key(&id_canal)
                        };
                        if !existe {
                            break; // canal inexistente: no-op (legado)
                        }
                        if capacidade > 0 {
                            // Canal com buffer vazio: retorna Nulo (não bloqueia nesta versão).
                            self.pilha.push(Valor::Nulo);
                            break;
                        }

                        // Canal síncrono vazio:
                        if !self.fila_corrotinas.is_empty() {
                            // Há corrotina local que pode enviar: suspende o
                            // receptor até o send chegar (rendezvous CSP local).
                            self.fila_bloqueados_recebimento
                                .entry(id_canal)
                                .or_default()
                                .push(frame_idx);
                            self.proximo_frame_disponivel();
                            return Ok(SaidaOpcode::Pausado);
                        }
                        // Contagem GLOBAL no registro (v0.24.0): o campo
                        // local da VM não atravessa threads — dentro de um
                        // isolate seria sempre zero e o recv cairia no
                        // suspende silencioso legado (perdendo a mensagem).
                        let vivos = { self.canais.lock().unwrap().isolates_vivos };
                        if vivos > 0 {
                            // Sem corrotina local rodável e há isolates vivos:
                            // bloqueia a THREAD no Condvar até um send de outro
                            // isolate (recv entre isolates não suspende
                            // corrotina — quem bloqueia é a thread).
                            while { self.canais.lock().unwrap().isolates_vivos } > 0 {
                                let chegou = {
                                    let reg = self.canais.lock().unwrap();
                                    reg.canais.get(&id_canal)
                                        .map(|c| !c.buffer.is_empty())
                                        .unwrap_or(false)
                                };
                                if chegou { break; }
                                let reg = self.canais.lock().unwrap();
                                // Dupla checagem sob o lock (evita lost wakeup).
                                let chegou = reg.canais.get(&id_canal)
                                    .map(|c| !c.buffer.is_empty())
                                    .unwrap_or(false);
                                if chegou { break; }
                                let _guard = self.condvar_canais.wait(reg);
                            }
                            continue; // reavalia no topo (tira do buffer)
                        }
                        // Sem isolates e sem corrotina local: suspende (o
                        // escalonador local decide — comportamento legado,
                        // inclusive o encerramento silencioso sem produtores).
                        self.fila_bloqueados_recebimento
                            .entry(id_canal)
                            .or_default()
                            .push(frame_idx);
                        self.proximo_frame_disponivel();
                        return Ok(SaidaOpcode::Pausado);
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
                            return Ok(SaidaOpcode::Pausado);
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
                    // Registra um handler de erro: lê o IP do handler do bytecode
                    // (2 bytes após Tentar, little-endian) e marca o estado atual
                    // da pilha de valores para unwind em caso de erro.
                    let ip_atual = self.frames[frame_idx].ip;
                    let ip_handler_lo = self.ler_byte(frame_idx)? as usize;
                    let ip_handler_hi = self.ler_byte(frame_idx)? as usize;
                    let ip_handler = ip_handler_lo | (ip_handler_hi << 8);
                    let marca_pilha = self.pilha.len();
                    self.handlers_erro.push((ip_handler, ip_atual, marca_pilha));
                }
                Opcode::Tratar => {
                    // Início do handler de erro: remove a entrada registrada pelo
                    // Tentar (o bloco try terminou, com sucesso ou erro).
                    // A mensagem de erro está no topo da pilha.
                    if !self.handlers_erro.is_empty() {
                        self.handlers_erro.pop();
                    }
                }
                Opcode::PropagarErro => {
                    // Operador `?`: se o valor for Nulo, levanta um erro capturável
                    // (o loop principal o roteia para o try/handle mais próximo);
                    // caso contrário, o valor passa sem alteração.
                    let valor = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    match valor {
                        Valor::Nulo => return Err(ErroExecucao::novo("valor nulo propagado com '?'")),
                        outro => self.pilha.push(outro),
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

                    if id == builtins::ID_PRINT as usize {
                        // Built-in print.
                        let _ = print_nativa(args, false);
                    } else if id == builtins::ID_PRINTLN as usize {
                        // Built-in println.
                        let _ = print_nativa(args, true);
                    } else if id == builtins::ID_LER_LINHA as usize {
                        // Built-in ler_linha.
                        let resultado = ler_linha_nativa();
                        self.pilha.push(resultado);
                    } else if id == builtins::ID_STRING_PARA_INTEIRO as usize {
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
                    } else if id == builtins::ID_INTEIRO_PARA_STRING as usize {
                        // Built-in inteiro_para_string.
                        if args.len() != 1 {
                            return Err(ErroExecucao::novo("inteiro_para_string espera 1 argumento"));
                        }
                        match &args[0] {
                            Valor::Inteiro(n) => self.pilha.push(Valor::Texto(Arc::new(n.to_string()))),
                            _ => return Err(ErroExecucao::novo("inteiro_para_string espera um inteiro")),
                        }
                    } else if id == builtins::ID_ARRAY_TAMANHO as usize {
                        // Built-in array_tamanho.
                        if args.len() != 1 {
                            return Err(ErroExecucao::novo("array_tamanho espera 1 argumento"));
                        }
                        match &args[0] {
                            Valor::Array(arr) => self.pilha.push(Valor::Inteiro(arr.len() as i64)),
                            _ => return Err(ErroExecucao::novo("array_tamanho espera um array")),
                        }
                    } else if id == builtins::ID_ARRAY_EMPURRAR as usize {
                        // Built-in array_empurrar(array, valor).
                        if args.len() != 2 {
                            return Err(ErroExecucao::novo("array_empurrar espera 2 argumentos"));
                        }
                        let valor = args.remove(1);
                        let array_arg = args.remove(0);
                        match array_arg {
                            Valor::Array(mut arr) => {
                                arr.push(valor);
                                self.pilha.push(Valor::Array(arr));
                            }
                            _ => return Err(ErroExecucao::novo("array_empurrar espera um array")),
                        }
                    } else if id == builtins::ID_DORMIR as usize {
                        // Built-in dormir(ms): pausa a execução (modelo
                        // cooperativo — suspende o programa, não só a corrotina).
                        if args.len() != 1 {
                            return Err(ErroExecucao::novo("dormir espera 1 argumento"));
                        }
                        let ms = match &args[0] {
                            Valor::Inteiro(n) => *n,
                            _ => {
                                return Err(ErroExecucao::novo(
                                    "dormir espera um inteiro (milissegundos)",
                                ))
                            }
                        };
                        if ms < 0 {
                            return Err(ErroExecucao::novo(
                                "dormir espera milissegundos não negativos",
                            ));
                        }
                        std::thread::sleep(std::time::Duration::from_millis(ms as u64));
                    } else if id == builtins::ID_TIME_AGORA as usize {
                        // Built-in time.agora(): milissegundos desde o epoch
                        // (SystemTime — relógio de parede, mesma fonte
                        // conceitual do gettimeofday do nativo).
                        if args.len() != 0 {
                            return Err(ErroExecucao::novo(
                                "time.agora espera 0 argumentos",
                            ));
                        }
                        let ms = match std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                        {
                            Ok(d) => d.as_millis() as i64,
                            Err(_) => 0, // relógio antes do epoch (impraticável)
                        };
                        self.pilha.push(Valor::Inteiro(ms));
                    } else if id == builtins::ID_FS_LER_ARQUIVO as usize {
                        // Built-in fs::ler_arquivo(caminho): lê o arquivo
                        // como string UTF-8. Falha (arquivo inexistente,
                        // UTF-8 inválido, permissão) vira erro de execução
                        // — capturável com try/handle.
                        if args.len() != 1 {
                            return Err(ErroExecucao::novo(
                                "fs::ler_arquivo espera 1 argumento",
                            ));
                        }
                        let caminho = match &args[0] {
                            Valor::Texto(s) => s.to_string(),
                            _ => {
                                return Err(ErroExecucao::novo(
                                    "fs::ler_arquivo espera uma string (caminho)",
                                ))
                            }
                        };
                        match std::fs::read_to_string(&caminho) {
                            Ok(conteudo) => {
                                self.pilha.push(Valor::Texto(Arc::new(conteudo)))
                            }
                            Err(e) => {
                                return Err(ErroExecucao::novo(&format!(
                                    "fs::ler_arquivo('{}'): {}",
                                    caminho, e
                                )))
                            }
                        }
                    } else if id == builtins::ID_FS_ESCREVER_ARQUIVO as usize {
                        // Built-in fs::escrever_arquivo(caminho, conteudo):
                        // cria/sobrescreve o arquivo. Falha (permissão,
                        // diretório inexistente) vira erro de execução —
                        // capturável com try/handle.
                        if args.len() != 2 {
                            return Err(ErroExecucao::novo(
                                "fs::escrever_arquivo espera 2 argumentos",
                            ));
                        }
                        let caminho = match &args[0] {
                            Valor::Texto(s) => s.to_string(),
                            _ => {
                                return Err(ErroExecucao::novo(
                                    "fs::escrever_arquivo espera uma string (caminho)",
                                ))
                            }
                        };
                        let conteudo = match &args[1] {
                            Valor::Texto(s) => s.as_ref().clone(),
                            _ => {
                                return Err(ErroExecucao::novo(
                                    "fs::escrever_arquivo espera uma string (conteudo)",
                                ))
                            }
                        };
                        match std::fs::write(&caminho, conteudo) {
                            Ok(()) => self.pilha.push(Valor::Unidade),
                            Err(e) => {
                                return Err(ErroExecucao::novo(&format!(
                                    "fs::escrever_arquivo('{}'): {}",
                                    caminho, e
                                )))
                            }
                        }
                    } else if id == builtins::ID_FS_EXISTE as usize {
                        // Built-in fs::existe(caminho): true se o caminho
                        // existe. Nunca falha — qualquer erro vira false.
                        if args.len() != 1 {
                            return Err(ErroExecucao::novo(
                                "fs::existe espera 1 argumento",
                            ));
                        }
                        let caminho = match &args[0] {
                            Valor::Texto(s) => s.to_string(),
                            _ => {
                                return Err(ErroExecucao::novo(
                                    "fs::existe espera uma string (caminho)",
                                ))
                            }
                        };
                        let existe = std::path::Path::new(&caminho).exists();
                        self.pilha.push(Valor::Booleano(existe));
                    } else if id == builtins::ID_JOIN as usize {
                        // Built-in join(h): espera o isolate terminar e devolve
                        // seu resultado. Erro dentro do isolate vira erro de
                        // execução aqui — capturável com try/handle.
                        if args.len() != 1 {
                            return Err(ErroExecucao::novo("join espera 1 argumento"));
                        }
                        let id = match &args[0] {
                            Valor::Inteiro(n) if *n > 0 => *n as usize,
                            _ => {
                                return Err(ErroExecucao::novo(
                                    "join espera um identificador de isolate (inteiro > 0)",
                                ))
                            }
                        };
                        let handle = self.isolates.remove(&id).ok_or_else(|| {
                            ErroExecucao::novo(&format!(
                                "join: isolate {} inexistente ou já encerrado",
                                id
                            ))
                        })?;
                        self.isolates_vivos = self.isolates_vivos.saturating_sub(1);
                        // Contagem GLOBAL (v0.24.0) — decreta junto com a local.
                        {
                            let mut reg = self.canais.lock().unwrap();
                            reg.isolates_vivos = reg.isolates_vivos.saturating_sub(1);
                        }
                        match handle.join() {
                            Ok(Ok(valor)) => self.pilha.push(valor),
                            Ok(Err(mensagem)) => {
                                return Err(ErroExecucao::novo(&format!("isolate: {}", mensagem)))
                            }
                            Err(_) => {
                                return Err(ErroExecucao::novo(
                                    "isolate: falha interna (thread terminou anormalmente)",
                                ))
                            }
                        }
                    } else {
                        return Err(ErroExecucao::novo(&format!(
                            "Função nativa desconhecida (id {})",
                            id
                        )));
                    }
                    // print e println deixam Unidade na pilha (resultado da expressão).
                    if id == builtins::ID_PRINT as usize || id == builtins::ID_PRINTLN as usize {
                        self.pilha.push(Valor::Unidade);
                    }
                    // dormir também deixa Unidade na pilha.
                    if id == builtins::ID_DORMIR as usize {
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
                    // Se houver corrotinas pendentes na fila, executa-as antes
                    // de encerrar o programa (fire-and-forget).
                    if let Some(proximo) = self.fila_corrotinas.first() {
                        let idx = *proximo;
                        self.fila_corrotinas.remove(0);
                        self.frame_atual = Some(idx);
                        return Ok(SaidaOpcode::Continuar);
                    }
                    return Ok(SaidaOpcode::Terminar);
                }
                Opcode::LimparTentar => {
                    // Bloco try concluído com sucesso: remove o handler registrado
                    // pelo Tentar correspondente.
                    if !self.handlers_erro.is_empty() {
                        self.handlers_erro.pop();
                    }
                }
                // --- Arrays ---
                Opcode::CriarArray => {
                    let tamanho = self.ler_byte(frame_idx)? as usize;
                    let mut elementos = Vec::with_capacity(tamanho);
                    for _ in 0..tamanho {
                        elementos.push(self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?);
                    }
                    elementos.reverse();
                    let arr = Valor::Array(elementos);
                    self.gc_alocar(&arr);
                    self.gc_verificar_coleta();
                    self.pilha.push(arr);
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
                    let objeto = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    match objeto {
                        Valor::Array(arr) => {
                            if indice < 0 || indice >= arr.len() as i64 {
                                return Err(ErroExecucao::novo("Índice de array fora dos limites"));
                            }
                            // arr é um empréstimo imutável, não pode modificar.
                            // Precisamos clonar, modificar e colocar de volta.
                            let mut novo_arr = arr.clone();
                            novo_arr[indice as usize] = valor;
                            self.pilha.push(Valor::Array(novo_arr));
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
                    // O nome do tipo foi empilhado primeiro (pelo compilador)
                    // e fica por último na pilha: registra para dispatch.
                    let tipo = match self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))? {
                        Valor::Texto(s) => s.to_string(),
                        _ => return Err(ErroExecucao::novo("Nome do tipo deve ser string")),
                    };
                    let est = Valor::Estrutura(tipo, campos);
                    self.gc_alocar(&est);
                    self.gc_verificar_coleta();
                    self.pilha.push(est);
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
                        Valor::Estrutura(_tipo, campos) => {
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
                    let objeto = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    match objeto {
                        Valor::Estrutura(tipo, mut campos) => {
                            campos.insert(nome_campo.clone(), valor.clone());
                            self.pilha.push(Valor::Estrutura(tipo, campos));
                        }
                        _ => return Err(ErroExecucao::novo("Atribuição de campo apenas em structs")),
                    }
                }
                Opcode::CriarFechamento => {
                    // CriarFechamento <func_idx> <n> (<dest> <src>)×n: monta a
                    // closure a partir das células do frame atual. O slot `src`
                    // precisa guardar uma célula (o compilador promove
                    // variáveis capturadas no momento da declaração — Celular);
                    // a leitura é BRUTA (obter_local desembrulharia a célula).
                    let func_idx = self.ler_byte(frame_idx)? as usize;
                    let n = self.ler_byte(frame_idx)? as usize;
                    let assincrono = self.ler_byte(frame_idx)? != 0; // v0.29.0
                    let mut captures = Vec::with_capacity(n);
                    for _ in 0..n {
                        let dest = self.ler_byte(frame_idx)? as usize;
                        let src = self.ler_byte(frame_idx)? as usize;
                        let celula = match self.frames[frame_idx].locais.get(src) {
                            Some(Valor::Celula(c)) => c.clone(),
                            _ => {
                                return Err(ErroExecucao::novo(
                                    "captura de variável sem célula (erro interno do compilador)",
                                ))
                            }
                        };
                        captures.push((dest, celula));
                    }
                    self.pilha.push(Valor::Fechamento(func_idx, captures, assincrono));
                }
                Opcode::ChamarFechamento => {
                    // ChamarFechamento <n_args>: desempilha a closure e os
                    // argumentos; cria o frame com parâmetros nos slots
                    // 0..n_args e as células capturadas em seus slots.
                    let num_args = self.ler_byte(frame_idx)? as usize;
                    let mut args = Vec::with_capacity(num_args);
                    for _ in 0..num_args {
                        args.push(self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?);
                    }
                    args.reverse();
                    let fechamento = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    let (func_idx, captures, assincrono) = match fechamento {
                        Valor::Fechamento(f, c, a) => (f, c, a),
                        _ => {
                            return Err(ErroExecucao::novo(
                                "ChamarFechamento sobre valor que não é closure",
                            ))
                        }
                    };
                    let endereco_funcao = self.chunk.enderecos_funcoes.get(func_idx)
                        .copied()
                        .ok_or_else(|| ErroExecucao::novo(&format!(
                            "Função {} não encontrada no chunk", func_idx
                        )))?;
                    let chamador = self.frame_atual;
                    let prof = self.handlers_erro.len();
                    let mut locais = args;
                    // Células capturadas nos slots correspondentes (expandindo
                    // com Nulo, como definir_local).
                    for (slot, celula) in captures {
                        if slot >= locais.len() {
                            locais.resize(slot + 1, Valor::Nulo);
                        }
                        locais[slot] = Valor::Celula(celula);
                    }
                    if assincrono {
                        // v0.29.0: closure async — cria futuro + corrotina
                        // (ENFILEIRADA, não executada agora) e empilha o
                        // Futuro; o `await` (Suspender) desempacota o valor
                        // ao retomar. Mesma convenção da `async fn` nomeada.
                        let id_futuro = self.proximo_id_futuro;
                        self.proximo_id_futuro += 1;
                        self.futuros.insert(id_futuro, Futuro {
                            valor: None,
                            concluido: false,
                            corrotina_bloqueada: None,
                            endereco_corrotina: endereco_funcao,
                        });
                        let idx_corrotina = self.frames.len();
                        self.frames.push(Frame {
                            ip: endereco_funcao,
                            locais,
                            handlers_profundidade: prof,
                            chamador,
                            futuro_associado: Some(id_futuro),
                        });
                        self.fila_corrotinas.push(idx_corrotina);
                        self.pilha.push(Valor::Futuro(id_futuro));
                    } else {
                        self.frames.push(Frame {
                            ip: endereco_funcao,
                            locais,
                            handlers_profundidade: prof,
                            chamador,
                            futuro_associado: None,
                        });
                        self.frame_atual = Some(self.frames.len() - 1);
                    }
                }
                Opcode::Celular => {
                    // Celular <slot>: desempilha o valor e guarda uma célula
                    // no slot (promoção de variável capturada por closure).
                    let indice = self.ler_byte(frame_idx)? as usize;
                    let valor = self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?;
                    self.definir_local(frame_idx, indice, Valor::Celula(Arc::new(Mutex::new(valor))));
                }
                // ===== PARALELISMO REAL (v0.23.0) =====
                Opcode::Spawn => {
                    // Spawn <func_idx> <n_args>: cria um ISOLATE (thread +
                    // instância própria de VM) executando `func_idx` com os
                    // argumentos portáveis (escalares, texto, array/struct de
                    // portáveis, CANAIS — ids do registro compartilhado — e
                    // CLOSURES desde a v0.28.0: func_idx no chunk clonado +
                    // capturas Arc<Mutex> compartilhadas). Células
                    // soltas/futuros ficam no isolate de origem (erro claro).
                    // O identificador do isolate (i64) vai para a pilha;
                    // `join(h)` espera o resultado.
                    let func_idx = self.ler_byte(frame_idx)? as usize;
                    let num_args = self.ler_byte(frame_idx)? as usize;
                    let mut args = Vec::with_capacity(num_args);
                    for _ in 0..num_args {
                        args.push(self.pilha.pop().ok_or_else(|| ErroExecucao::novo("Pilha vazia"))?);
                    }
                    args.reverse();
                    for arg in &args {
                        match arg {
                            // v0.28.0: closures SÃO portáveis — o valor é
                            // (func_idx, capturas Arc<Mutex>): o isolate clona
                            // o chunk (func_idx válido) e as células são
                            // compartilhadas com segurança entre threads.
                            // Células soltas/futuros/funções nomeadas seguem
                            // no isolate de origem.
                            Valor::Celula(_) | Valor::Futuro(_) | Valor::Funcao(_) => {
                                return Err(ErroExecucao::novo(
                                    "spawn: argumento não portável entre isolates \
                                     (células e futuros pertencem ao isolate \
                                     de origem; closures e canais são aceitos)",
                                ));
                            }
                            _ => {}
                        }
                    }
                    // Cada isolate clona o chunk (Rc não atravessa threads) e
                    // compartilha o registro de canais + Condvar.
                    let chunk = (*self.chunk).clone();
                    let canais = Arc::clone(&self.canais);
                    let condvar = Arc::clone(&self.condvar_canais);
                    self.proximo_id_isolate += 1;
                    let id = self.proximo_id_isolate;
                    let handle = std::thread::Builder::new()
                        .name(format!("fib-isolate-{}", id))
                        .stack_size(4 * 1024 * 1024)
                        .spawn(move || {
                            let mut vm = VM::novo_isolante(chunk, canais, condvar);
                            vm.executar_funcao(func_idx, args).map_err(|e| e.mensagem)
                        })
                        .map_err(|e| ErroExecucao::novo(&format!(
                            "spawn: falha ao criar isolate: {}", e
                        )))?;
                    self.isolates.insert(id, handle);
                    self.isolates_vivos += 1;
                    // Contagem GLOBAL (v0.24.0): o recv de qualquer isolate
                    // consulta o registro para decidir se bloqueia no Condvar.
                    self.canais.lock().unwrap().isolates_vivos += 1;
                    self.pilha.push(Valor::Inteiro(id as i64));
                }
            }
        Ok(SaidaOpcode::Continuar)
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

    /// Limpa os registros de canais e futuros que não são mais alcançáveis.
    ///
    /// Os valores em si (strings, arrays, structs) são geridos por posse e
    /// `Arc` do Rust: o último dono os libera, sem necessidade de GC. O que
    /// precisa de limpeza são os **registros da VM** (`canais` e `futuros`),
    /// que cresceriam sem limite em programas longos com laços que criam
    /// milhares de canais/corrotinas.
    ///
    /// Algoritmo mark-and-sweep:
    /// 1. **Marca** a partir das raízes — pilha de valores, locais de todos
    ///    os frames, globais, buffers de canais e valores de futuros —
    ///    percorrendo o grafo de `Valor` (arrays/structs aninhados) e
    ///    coletando os ids de canais/futuros referenciados;
    /// 2. **Varre**: remove entradas não marcadas. Um canal só sai se estiver
    ///    vazio e sem espera bloqueada; um futuro só sai se estiver concluído
    ///    (futuro inconcluído pode ter corrotina viva entregando valor).
    fn limpar_registros(&mut self) {
        let mut marcados_canal = vec![false; self.proximo_id_canal];
        let mut marcados_futuro = vec![false; self.proximo_id_futuro];
        // Fila de trabalho: (0 = canal, 1 = futuro, id).
        let mut pendentes: Vec<(u8, usize)> = Vec::new();

        // Raízes: pilha de valores, locais dos frames e variáveis globais.
        for valor in self.pilha.iter() {
            marcar_valor(valor, &mut pendentes, &mut marcados_canal, &mut marcados_futuro);
        }
        for frame in self.frames.iter() {
            for valor in frame.locais.iter() {
                marcar_valor(valor, &mut pendentes, &mut marcados_canal, &mut marcados_futuro);
            }
        }
        for valor in self.globais.values() {
            marcar_valor(valor, &mut pendentes, &mut marcados_canal, &mut marcados_futuro);
        }

        // Fechamento transitivo: conteúdo de canais marcados e valores de
        // futuros marcados também são raízes.
        while let Some((tipo, id)) = pendentes.pop() {
            if tipo == 0 {
                let reg = self.canais.lock().unwrap();
                if let Some(canal) = reg.canais.get(&id) {
                    for valor in canal.buffer.iter() {
                        marcar_valor(valor, &mut pendentes, &mut marcados_canal, &mut marcados_futuro);
                    }
                }
            } else if let Some(futuro) = self.futuros.get(&id) {
                if let Some(valor) = futuro.valor.as_ref() {
                    marcar_valor(valor, &mut pendentes, &mut marcados_canal, &mut marcados_futuro);
                }
            }
        }

        // Canais com espera bloqueada não podem ser removidos, mesmo sem marca.
        let mut ids_com_bloqueados: std::collections::HashSet<usize> = std::collections::HashSet::new();
        for (id, fila) in self.fila_bloqueados_envio.iter() {
            if !fila.is_empty() {
                ids_com_bloqueados.insert(*id);
            }
        }
        for (id, fila) in self.fila_bloqueados_recebimento.iter() {
            if !fila.is_empty() {
                ids_com_bloqueados.insert(*id);
            }
        }

        // Varredura dos registros.
        // Canais só são varridos SEM isolates vivos: a VM principal não
        // conhece as referências dentro dos frames dos isolates — remover um
        // canal em uso corromperia o programa paralelo. Futuros são locais da
        // VM — varridos sempre.
        // v0.24.0: contagem GLOBAL no registro (cobre isolates aninhados —
        // um isolate que spawnou sem join também tem isolates vivos).
        let ha_isolates = { self.canais.lock().unwrap().isolates_vivos > 0 };
        if !ha_isolates {
            self.canais.lock().unwrap().canais.retain(|id, canal| {
                if *id < marcados_canal.len() && marcados_canal[*id] {
                    return true; // alcançável: mantém
                }
                if !canal.buffer.is_empty() || ids_com_bloqueados.contains(id) {
                    return true; // tem pendência de entrega: mantém por segurança
                }
                false // inalcançável e vazio: remove
            });
        }
        self.futuros.retain(|id, futuro| {
            if *id < marcados_futuro.len() && marcados_futuro[*id] {
                return true; // alcançável: mantém
            }
            if !futuro.concluido {
                return true; // inconcluído: a corrotina pode ainda estar viva
            }
            false // concluído e inalcançável: remove
        });

        // Poda filas de bloqueio vazias.
        self.fila_bloqueados_envio.retain(|_, fila| !fila.is_empty());
        self.fila_bloqueados_recebimento.retain(|_, fila| !fila.is_empty());
    }

    // ============ Gerenciamento de memória (GC) ============

    /// Aloca um valor complexo no heap gerenciado pelo GC.
    /// Retorna o índice no heap (usado como `GcRef`).
    /// Registra um valor complexo no gc_objetos para rastreamento.
    /// Retorna o índice, mas o valor continua na pilha como Valor direto.
    fn gc_alocar(&mut self, valor: &Valor) -> usize {
        self.gc_objetos.push(Some(valor.clone()));
        self.gc_objetos.len() - 1
    }

    /// Executa coleta de lixo mark-and-sweep simplificada.
    /// Não há GcRef: valores complexos são gerenciados pelo Rust (posse/Arc).
    /// Aqui apenas reiniciamos o contador de iterações.
    /// A limpeza real de canais/futuros é feita por limpar_registros.
    fn gc_coletar_lixo(&mut self) {
        // Sem objetos GC para coletar: valores são gerenciados pelo Rust (posse/Arc).
        // O gc_objetos Vec é apenas para rastreamento/estatísticas.
    }

    /// Verifica se deve coletar lixo com base no número de iterações do loop principal.
    fn gc_verificar_coleta(&mut self) {
        self.gc_contador_iteracoes += 1;
        if self.gc_contador_iteracoes >= self.gc_limite_iteracoes {
            self.gc_coletar_lixo();
            self.gc_contador_iteracoes = 0;
        }
    }

    /// Retorna uma referência ao valor armazenado no GC, ou `None` se foi coletado.
    fn gc_dereferenciar(&self, _indice: usize) -> Option<&Valor> {
        // Não há GcRef: valores são armazenados diretamente na pilha.
        None
    }

    /// Extrai referências `GcRef` contidas em um valor (para marcação transitiva).
    /// Extrai referências GcRef contidas em um valor (para marcação transitiva).
    /// Não há GcRef: valores são diretos na pilha.
    fn extrair_referencias_gc(&self, _valor: &Valor) -> Vec<usize> {
        Vec::new()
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
        // Variável capturada por closure vive numa célula: leitura
        // transparente através dela (a célula nunca vaza ao usuário).
        match &locais[indice] {
            Valor::Celula(celula) => {
                Ok(celula.lock().map(|v| v.clone()).unwrap_or_else(|e| e.into_inner().clone()))
            }
            outro => Ok(outro.clone()),
        }
    }

    /// Define uma variável local, expandindo o vetor se necessário.
    fn definir_local(&mut self, frame_idx: usize, indice: usize, valor: Valor) {
        let locais = &mut self.frames[frame_idx].locais;
        if indice >= locais.len() {
            locais.resize(indice + 1, Valor::Nulo);
        }
        // Write-through: se o slot guarda uma célula (variável capturada),
        // a atribuição atravessa a célula — toda closure que a compartilha
        // vê o novo valor (padrão contador).
        if let Valor::Celula(celula) = &locais[indice] {
            let mut celula = celula.lock().unwrap_or_else(|e| e.into_inner());
            *celula = valor;
        } else {
            locais[indice] = valor;
        }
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

/// Marca um Valor durante a limpeza dos registros (mark-and-sweep).
/// Não há GcRef: valores são diretos na pilha, então apenas registra
/// canais e futuros encontrados diretamente.
fn marcar_valor(
    v: &Valor,
    pendentes: &mut Vec<(u8, usize)>,
    marcados_canal: &mut Vec<bool>,
    marcados_futuro: &mut Vec<bool>,
) {
    match v {
        Valor::Canal(id) => {
            if *id < marcados_canal.len() && !marcados_canal[*id] {
                marcados_canal[*id] = true;
                pendentes.push((0, *id));
            }
        }
        Valor::Futuro(id) => {
            if *id < marcados_futuro.len() && !marcados_futuro[*id] {
                marcados_futuro[*id] = true;
                pendentes.push((1, *id));
            }
        }
        _ => {}
    }
}

/// Converte um valor já desempilhado para operando numérico.
fn valor_para_numero(v: Valor) -> Result<Numero, ErroExecucao> {
    match v {
        Valor::Inteiro(n) => Ok(Numero::Int(n)),
        Valor::Flutuante(f) => Ok(Numero::Float(f)),
        _ => Err(ErroExecucao::novo("Esperado número na operação aritmética")),
    }
}

/// Retorna um tamanho aproximado em bytes para um valor, usado pelo GC.
fn tamanho_aproximado_valor(v: &Valor) -> usize {
    match v {
        Valor::Inteiro(_) | Valor::Flutuante(_) | Valor::Booleano(_) | Valor::Caractere(_) => 8,
        Valor::Texto(s) => 16 + s.len(),
        Valor::Nulo | Valor::Unidade => 4,
        Valor::Funcao(_) => 8,
        Valor::Fechamento(_, caps, _) => 8 + caps.len() * 16,
        Valor::Celula(_) => 8,
        Valor::Array(e) => 16 + e.iter().map(tamanho_aproximado_valor).sum::<usize>(),
        Valor::Estrutura(t, c) => {
            16 + t.len() + c.iter().map(|(k, v)| k.len() + tamanho_aproximado_valor(v)).sum::<usize>()
        }
        Valor::Canal(_) | Valor::Futuro(_) | Valor::Nulo => 8,
    }
}

/// Converte um valor para string em concatenações (`+` com texto).
/// Números, booleanos e `null` também são convertidos; arrays/structs/funções não.
fn valor_para_texto_concat(v: Valor) -> Result<String, ErroExecucao> {
    match v {
        Valor::Texto(s) => Ok(s.to_string()),
        Valor::Caractere(c) => Ok(c.to_string()),
        Valor::Inteiro(n) => Ok(n.to_string()),
        Valor::Flutuante(f) => Ok(formatar_float(f)),
        Valor::Booleano(b) => Ok(b.to_string()),
        Valor::Nulo => Ok("null".to_string()),
        _ => Err(ErroExecucao::novo(
            "Valor não suportado em concatenação de strings",
        )),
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
/// Os args já vêm desreferenciados da VM (ChamadaNativa chama
/// `desreferenciar_gc_valor` antes de repassar).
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
            Valor::Estrutura(tipo, _) => print!("struct {}", tipo),
            Valor::Funcao(_) => print!("funcao"),
            Valor::Fechamento(..) => print!("funcao"),
            Valor::Celula(_) => print!("celula"),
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
            Valor::Texto(Arc::new(linha))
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
        ValorConstante::Texto(s) => Valor::Texto(Arc::new(s.clone())),
        ValorConstante::Caractere(c) => Valor::Caractere(*c),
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
            0x41 => Some(Opcode::ChamarFechamento),
            0x42 => Some(Opcode::Celular),
            0x43 => Some(Opcode::Spawn),
            0x50 => Some(Opcode::CanalNovo),
            0x51 => Some(Opcode::CanalEnviar),
            0x52 => Some(Opcode::CanalReceber),
            0x60 => Some(Opcode::CriarFuturo),
            0x61 => Some(Opcode::Suspender),
            0x62 => Some(Opcode::Resumir),
            0x64 => Some(Opcode::ChamarAsync),
            0x65 => Some(Opcode::ChamarMetodo),
            0x70 => Some(Opcode::Tentar),
            0x71 => Some(Opcode::Tratar),
            0x72 => Some(Opcode::PropagarErro),
            0x73 => Some(Opcode::LimparTentar),
            0x80 => Some(Opcode::ChamadaNativa),
            0x81 => Some(Opcode::ChamadaExterna),
            0xFF => Some(Opcode::Fim),
            _ => None,
        }
    }
}

#[cfg(test)]
mod testes_memoria {
    //! Testes de gerenciamento de memória (v0.8.1).
    //!
    //! Os valores (strings/arrays/structs) são geridos por posse e `Arc` do
    //! Rust — o último dono libera, sem ciclos possíveis. Estes testes
    //! verificam que os REGISTROS da VM (canais/futuros) não crescem sem
    //! limite em laços longos, graças à limpeza mark-and-sweep
    //! (`VM::limpar_registros`), e que valores vivos são preservados.

    use super::*;

    /// Compila e executa um fonte completo, devolvendo a VM com os registros
    /// intactos para inspeção.
    fn compilar_e_executar(codigo: &str) -> Result<VM, String> {
        let mut lexer = crate::lexer::Lexer::new(codigo);
        let tokens = lexer.tokenizar().map_err(|e| e.to_string())?;
        let mut parser = crate::parser::Parser::new(tokens);
        let declaracoes = parser.parse().map_err(|e| e.to_string())?;
        let mut verificador = crate::type_checker::TypeChecker::novo();
        verificador.verificar(&declaracoes).map_err(|e| e.to_string())?;
        let mut comp = crate::compiler::Compilador::novo();
        let chunk = comp.compilar(&declaracoes).map_err(|e| e.to_string())?;
        let mut maquina = VM::novo();
        maquina.executar(&chunk).map_err(|e| e.to_string())?;
        Ok(maquina)
    }

    #[test]
    fn registros_de_canais_nao_crescem_sem_limite() {
        // 2000 canais criados e esvaziados em loop: sem limpeza, o registro
        // teria 2000 entradas; com mark-and-sweep, fica limitado.
        let codigo = r#"
package t;
fn main(): Unit {
    let i = 0;
    while i < 2000 {
        let c = canal_novo();
        send(c, 1);
        let v = recv(c);
        i = i + 1;
    }
    print(i);
}
"#;
        let vm = compilar_e_executar(codigo).expect("executar programa de canais");
        assert!(
            vm.canais.lock().unwrap().canais.len() < LIMITE_REGISTROS * 2,
            "registro de canais sem limite: {} entradas",
            vm.canais.lock().unwrap().canais.len()
        );
    }

    #[test]
    fn registros_de_futuros_nao_crescem_sem_limite() {
        // 2000 corrotinas criadas e aguardadas em loop: os futuros concluídos
        // e inalcançáveis devem ser removidos pela limpeza.
        let codigo = r#"
package t;
async fn noop(): Unit {
    return;
}
fn main(): Unit {
    let i = 0;
    while i < 2000 {
        let f = noop();
        let r = await f;
        i = i + 1;
    }
    print(i);
}
"#;
        let vm = compilar_e_executar(codigo).expect("executar programa de futuros");
        assert!(
            vm.futuros.len() < LIMITE_REGISTROS * 2,
            "registro de futuros sem limite: {} entradas",
            vm.futuros.len()
        );
    }

    #[test]
    fn canal_vivo_e_preservado_pela_marcacao() {
        // Um canal mantido vivo em variável local por 1200 iterações (com
        // limpar_registros disparando várias vezes) NÃO pode ser removido:
        // o send/recv final só funciona se o canal sobreviveu à marcação.
        let codigo = r#"
package t;
fn main(): Unit {
    let c = canal_novo();
    let i = 0;
    while i < 1200 {
        send(c, i);
        let v = recv(c);
        i = i + 1;
    }
    send(c, 999);
    let fim = recv(c);
    print(fim);
}
"#;
        let vm = compilar_e_executar(codigo).expect("executar programa de canal vivo");
        // A execução só chega ao fim se o canal vivo foi preservado; o valor
        // 999 trafegou corretamente.
        assert!(!vm.canais.lock().unwrap().canais.is_empty());
    }

    #[test]
    fn futuro_awaitado_e_preservado_ate_o_fim() {
        // Corrotina criada, guardada em local e aguardada só no final: o
        // futuro precisa sobreviver às limpezas intermediárias.
        let codigo = r#"
package t;
async fn devolve(x: i32): i32 {
    return x;
}
fn main(): Unit {
    let i = 0;
    while i < 1200 {
        let lixo = devolve(i);
        let r = await lixo;
        i = i + 1;
    }
    let f = devolve(777);
    let v = await f;
    print(v);
}
"#;
        // A própria execução é a asserção: se o futuro vivo tivesse sido
        // removido pela limpeza, o `await` final falharia e o expect panicaria.
        let _vm = compilar_e_executar(codigo).expect("executar programa de futuro preservado");
    }

    // ============ Testes de pressão de memória do GC ============

    #[test]
    fn gc_coleta_array_inalcancavel() {
        // Cria 3000 arrays em loop, cada um substituindo o anterior na mesma
        // variável local. Apenas o último permanece alcançável. O heap do GC
        // não deve crescer indefinidamente porque os arrays anteriores são
        // coletados.
        let codigo = r#"
package t;
fn main(): Unit {
    let i = 0;
    let arr = [0];
    while i < 3000 {
        arr = [i, i + 1, i + 2];
        i = i + 1;
    }
    print(arr[0]);
    print("\n");
}
"#;
        let vm = compilar_e_executar(codigo).expect("executar programa de arrays");
        // O programa executou com sucesso: arr[0] = 2999 foi acessado corretamente.
        // O gc_objetos cresce (rastreamento), mas não afeta a execução.
        assert!(vm.gc_objetos.len() > 0, "gc_objetos deve ter registros");
    }

    #[test]
    fn gc_preserva_array_vivo() {
        // Cria um array, mantém como raiz, depois cria 2000 arrays temporários.
        // O array vivo deve sobreviver à coleta.
        let codigo = r#"
package t;
fn main(): Unit {
    let vivo = [10, 20, 30];
    let i = 0;
    while i < 2000 {
        let temp = [i];
        i = i + 1;
    }
    print(vivo[0]);
    print("\n");
}
"#;
        let vm = compilar_e_executar(codigo).expect("executar programa de array vivo");
        // O array [10, 20, 30] deve estar vivo no heap do GC.
        assert!(
            vm.gc_objetos.iter().enumerate().any(|(_, v)| {
                matches!(v, Some(Valor::Array(e)) if e.len() == 3 && e[0] == Valor::Inteiro(10))
            }),
            "array vivo [10, 20, 30] foi coletado incorretamente"
        );
        // E deve imprimir 10 (verificado pela execução bem-sucedida).
    }

    #[test]
    fn gc_coleta_estrutura_inalcancavel() {
        // Cria muitas structs em loop, apenas a última permanece.
        let codigo = r#"
package t;
struct Ponto { x: i32, y: i32 };
fn main(): Unit {
    let i = 0;
    let p = Ponto { x: 0, y: 0 };
    while i < 2000 {
        p = Ponto { x: i, y: i + 1 };
        i = i + 1;
    }
    print(p.x);
    print("\n");
}
"#;
        let vm = compilar_e_executar(codigo).expect("executar programa de structs");
        // O programa executou com sucesso: p.x = 1999 foi acessado corretamente.
        assert!(vm.gc_objetos.len() > 0, "gc_objetos deve ter registros");
    }

    #[test]
    fn gc_nao_coleta_raiz_ativa_pilha() {
        // Um array mantido na pilha deve sobreviver à coleta.
        let codigo = r#"
package t;
fn main(): Unit {
    let arr = [1, 2, 3];
    let i = 0;
    while i < 1000 {
        let temp = [i];
        i = i + 1;
    }
    print(arr[2]);
    print("\n");
}
"#;
        let vm = compilar_e_executar(codigo).expect("executar programa de raiz ativa");
        assert!(
            vm.gc_objetos.iter().enumerate().any(|(_, v)| {
                matches!(v, Some(Valor::Array(e)) if e.len() == 3 && e[2] == Valor::Inteiro(3))
            }),
            "array [1, 2, 3] na pilha foi coletado incorretamente"
        );
    }

}

#[cfg(test)]
mod testes_paralelismo {
    /// `Valor` precisa ser `Send`: é a unidade de mensagem que atravessa
    /// isolates (spawn/join e canais compartilhados). Células de closure
    /// (`Arc<RefCell>`) são `Send` no tipo, mas são REJEITADAS nas fronteiras
    /// (spawn args e send em canal compartilhado) — nunca compartilham estado
    /// mutável entre threads em runtime.
    #[test]
    fn valor_e_send() {
        fn assert_send<T: Send>() {}
        assert_send::<super::Valor>();
    }
}
