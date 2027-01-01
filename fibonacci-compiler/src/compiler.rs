//! Compilador de AST para bytecode (versão 0.2).
//! Percorre a AST e emite instruções da VM fibonacci.
//! Novidades na v0.2:
//!   - Tabela de símbolos de funções para chamadas reais
//!   - Cada função compila para seu próprio bloco de bytecode
//!   - ChamarFuncao salta para o endereço da função, RetornarFuncao restaura o frame

use std::collections::HashMap;

use crate::ast::*;
use crate::bytecode::{Chunk, FuncaoExternaInfo, Instrucao, Opcode, ValorConstante};

/// Erro de compilação.
#[derive(Debug)]
pub struct ErroCompilacao {
    pub mensagem: String,
}

impl ErroCompilacao {
    fn novo(mensagem: &str) -> Self {
        Self { mensagem: mensagem.to_string() }
    }
}

impl std::fmt::Display for ErroCompilacao {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.mensagem)
    }
}

/// Entrada da tabela de símbolos de funções.
#[derive(Debug, Clone)]
pub struct SimboloFuncao {
    pub nome: String,
    pub endereco: usize,   // posição no bytecode onde a função começa
    pub num_parametros: usize,
    pub eh_externa: bool,  // true se é função FFI (extern "C")
    /// Índice em `Chunk::funcoes_externas` quando `eh_externa` é true.
    pub indice_externo: Option<usize>,
    /// true se a função é `async fn`: chamadas geram corrotina + futuro.
    pub eh_async: bool,
}

pub struct Compilador {
    chunk: Chunk,
    contador_locais: usize,
    tabela_simbolos: Vec<SimboloFuncao>,
    variaveis_locais: HashMap<String, usize>, // nome -> índice local
    funcao_atual: Option<String>,
    funcoes_externas: Vec<FuncaoExternaInfo>,
    /// Saltos pendentes para correção posterior (posição, rótulo)
    pendentes_salto: Vec<(usize, String)>,
    /// Pilha de contextos de laço para `break`/`continue`:
    /// cada entrada guarda as posições dos saltos `break` pendentes
    /// (corrigidos no fim do laço) e o destino do `continue` (início do laço).
    pilha_lacos: Vec<(Vec<usize>, usize)>,
    /// Posições (no chunk pré-deslocamento) dos operandos de IP dos `Tentar`.
    /// São corrigidas em +3 após a inserção do Pulo inicial no início do `compilar`.
    posicoes_tentar: Vec<usize>,
}

impl Compilador {
    pub fn novo() -> Self {
        Self {
            chunk: Chunk::novo(),
            contador_locais: 0,
            tabela_simbolos: Vec::new(),
            variaveis_locais: HashMap::new(),
            funcao_atual: None,
            funcoes_externas: Vec::new(),
            pendentes_salto: Vec::new(),
            pilha_lacos: Vec::new(),
            posicoes_tentar: Vec::new(),
        }
    }

    pub fn compilar(&mut self, declaracoes: &[Declaracao]) -> Result<Chunk, ErroCompilacao> {
        // Primeira passagem: coletar funções (internas e externas) na tabela de
        // símbolos, preservando a ordem de declaração para que chamadas possam
        // referenciar funções declaradas mais tarde no arquivo.
        for decl in declaracoes {
            match decl {
                Declaracao::Funcao { nome, parametros, assincrono, .. } => {
                    self.tabela_simbolos.push(SimboloFuncao {
                        nome: nome.clone(),
                        endereco: 0, // será preenchido na segunda passagem
                        num_parametros: parametros.len(),
                        eh_externa: false,
                        indice_externo: None,
                        eh_async: *assincrono,
                    });
                }
                Declaracao::FuncaoExterna { nome, biblioteca, parametros, retorno, variadica } => {
                    let indice = self.funcoes_externas.len();
                    self.funcoes_externas.push(FuncaoExternaInfo {
                        nome: nome.clone(),
                        biblioteca: biblioteca.clone(),
                        parametros: parametros.iter().map(|(_, t)| t.clone()).collect(),
                        retorno: retorno.clone().unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade)),
                        variadica: *variadica,
                    });
                    self.tabela_simbolos.push(SimboloFuncao {
                        nome: nome.clone(),
                        endereco: 0,
                        num_parametros: parametros.len(),
                        eh_externa: true,
                        indice_externo: Some(indice),
                        eh_async: false,
                    });
                }
                Declaracao::Impl { tipo_alvo, metodos, .. } => {
                    // Métodos de `impl` são registrados como funções com nome
                    // manglingado "Tipo.metodo" (dispatch via ChamarMetodo).
                    for m in metodos {
                        self.tabela_simbolos.push(SimboloFuncao {
                            nome: format!("{}.{}", tipo_alvo, m.nome),
                            endereco: 0,
                            num_parametros: m.parametros.len(),
                            eh_externa: false,
                            indice_externo: None,
                            eh_async: m.assincrono,
                        });
                    }
                }
                _ => {}
            }
        }

        // Tabela de dispatch de métodos: "Tipo.metodo" -> índice na tabela
        // de símbolos (consultada pelo opcode ChamarMetodo em runtime).
        for decl in declaracoes {
            if let Declaracao::Impl { tipo_alvo, metodos, .. } = decl {
                for m in metodos {
                    let chave = format!("{}.{}", tipo_alvo, m.nome);
                    if let Some(pos) = self.tabela_simbolos.iter().position(|s| s.nome == chave) {
                        self.chunk.tabelas_impl.insert(chave, pos);
                    }
                }
            }
        }

        // Segunda passagem: emitir bytecode para cada declaração
        for decl in declaracoes {
            self.compilar_declaracao(decl)?;
        }

        // Preencher endereços_funcoes no chunk com os endereços reais
        for simbolo in &self.tabela_simbolos {
            self.chunk.enderecos_funcoes.push(simbolo.endereco);
        }

        // Encontrar endereço de main e emitir salto no início
        if let Some(main_simbolo) = self.tabela_simbolos.iter().find(|s| s.nome == "main") {
            // O endereço de main será deslocado por 3 bytes (o Pulo que vamos inserir).
            // O salto é relativo ao byte seguinte ao operando: como o Pulo ocupa
            // exatamente 3 bytes, o deslocamento é o endereço original de main.
            let deslocamento_main = main_simbolo.endereco;

            // Recriar o chunk com Pulo no início
            let mut novo_codigo = Vec::new();
            let mut novas_linhas = Vec::new();

            // Pulo para main (deslocamento relativo de 16 bits)
            novo_codigo.push(Opcode::Pulo as u8);
            novas_linhas.push(0);
            novo_codigo.push((deslocamento_main & 0xFF) as u8);
            novas_linhas.push(0);
            novo_codigo.push(((deslocamento_main >> 8) & 0xFF) as u8);
            novas_linhas.push(0);
            
            // Copiar o código existente
            novo_codigo.extend_from_slice(&self.chunk.codigo);
            novas_linhas.extend_from_slice(&self.chunk.linhas);
            
            self.chunk.codigo = novo_codigo;
            self.chunk.linhas = novas_linhas;
            
            // Ajustar endereços_funcoes (deslocados por 3 bytes do Pulo)
            for endereco in self.chunk.enderecos_funcoes.iter_mut() {
                *endereco += 3;
            }

            // Ajustar os IPs de handler embutidos nos operandos de `Tentar`
            // (endereços absolutos gravados antes do deslocamento do Pulo).
            for pos in &self.posicoes_tentar {
                let idx = pos + 3;
                if idx + 1 < self.chunk.codigo.len() {
                    let valor = u16::from_le_bytes([
                        self.chunk.codigo[idx],
                        self.chunk.codigo[idx + 1],
                    ]);
                    let bytes = valor.wrapping_add(3).to_le_bytes();
                    self.chunk.codigo[idx] = bytes[0];
                    self.chunk.codigo[idx + 1] = bytes[1];
                }
            }
        }

        // Marca fim do programa
        self.emitir_instrucao(Instrucao::Fim, 0);

        // Anexa a tabela de funções externas ao chunk (usada pela VM via dlsym).
        self.chunk.funcoes_externas = self.funcoes_externas.clone();

        Ok(std::mem::replace(&mut self.chunk, Chunk::novo()))
    }

    fn compilar_declaracao(&mut self, decl: &Declaracao) -> Result<(), ErroCompilacao> {
        match decl {
            Declaracao::Funcao { nome, parametros, corpo, .. } => {
                // Registra que estamos compilando esta função
                self.funcao_atual = Some(nome.clone());
                self.contador_locais = 0;
                self.variaveis_locais.clear();
                self.pilha_lacos.clear();

                // Registra parâmetros como variáveis locais (índices 0, 1, 2, ...)
                for (i, (nome_param, _)) in parametros.iter().enumerate() {
                    self.variaveis_locais.insert(nome_param.clone(), i);
                }
                self.contador_locais = parametros.len();

                // Marca o início da função na tabela de símbolos (endereço real agora)
                if let Some(simbolo) = self.tabela_simbolos.iter_mut().find(|s| s.nome == *nome) {
                    simbolo.endereco = self.chunk.codigo.len();
                }

                // Compila o corpo da função (parâmetros já estão nos locais do frame)
                self.compilar_bloco(corpo)?;

                // Se o corpo não terminar com Retornar, adiciona RetornarFuncao
                let ultimo = self.chunk.codigo.last();
                if ultimo != Some(&(Opcode::RetornarFuncao as u8)) {
                    self.emitir_instrucao(Instrucao::RetornarFuncao, 0);
                }

                self.funcao_atual = None;
                Ok(())
            }
            Declaracao::VariavelGlobal { nome, valor, .. } => {
                self.compilar_expressao(valor)?;
                self.emitir_instrucao(Instrucao::ArmazenarGlobal, 0);
                Ok(())
            }
            Declaracao::Constante { valor, .. } => {
                self.compilar_expressao(valor)?;
                self.emitir_instrucao(Instrucao::ArmazenarGlobal, 0);
                Ok(())
            }
            Declaracao::Impl { tipo_alvo, metodos, .. } => {
                // Cada método de impl é compilado como função de nível
                // superior com nome manglingado "Tipo.metodo" — o dispatch
                // em runtime é feito pelo opcode ChamarMetodo.
                for m in metodos {
                    let nome_mang = format!("{}.{}", tipo_alvo, m.nome);
                    self.funcao_atual = Some(nome_mang.clone());
                    self.contador_locais = 0;
                    self.variaveis_locais.clear();
                    self.pilha_lacos.clear();

                    // Parâmetros são locais do frame: `self` no slot 0,
                    // demais argumentos depois.
                    for (i, (nome_param, _)) in m.parametros.iter().enumerate() {
                        self.variaveis_locais.insert(nome_param.clone(), i);
                    }
                    self.contador_locais = m.parametros.len();

                    // Marca o início do método na tabela de símbolos.
                    if let Some(simbolo) = self.tabela_simbolos.iter_mut().find(|s| s.nome == nome_mang) {
                        simbolo.endereco = self.chunk.codigo.len();
                    }

                    // Compila o corpo (parâmetros já estão nos locais do frame)
                    self.compilar_bloco(&m.corpo)?;

                    // Se o corpo não terminar com Retornar, adiciona RetornarFuncao
                    let ultimo = self.chunk.codigo.last();
                    if ultimo != Some(&(Opcode::RetornarFuncao as u8)) {
                        self.emitir_instrucao(Instrucao::RetornarFuncao, 0);
                    }

                    self.funcao_atual = None;
                }
                Ok(())
            }
            Declaracao::Estrutura { .. } | Declaracao::Enumeracao { .. } |
            Declaracao::TipoAlias { .. } | Declaracao::Trait { .. } |
            Declaracao::Importacao { .. } => {
                // Declarações de tipo não geram bytecode (a VM é dinâmica).
                Ok(())
            }
            Declaracao::FuncaoExterna { .. } => {
                // Já registrada na primeira passagem; não gera bytecode.
                Ok(())
            }
        }
    }

    fn compilar_bloco(&mut self, bloco: &Bloco) -> Result<(), ErroCompilacao> {
        for (idx, comando) in bloco.comandos.iter().enumerate() {
                self.compilar_comando(comando)?;
        }
        Ok(())
    }

    fn compilar_comando(&mut self, comando: &Comando) -> Result<(), ErroCompilacao> {
        match comando {
            Comando::DeclaracaoLocal { nome, valor, .. } => {
                self.compilar_expressao(valor)?;
                let indice = self.contador_locais;
                self.variaveis_locais.insert(nome.clone(), indice);
                self.emitir_instrucao(Instrucao::ArmazenarLocal, 0);
                self.emitir_byte(indice as u8, 0);
                self.contador_locais += 1;
                Ok(())
            }
            Comando::Expressao(expressao) => {
                self.compilar_expressao(expressao)?;
                // Descarta o resultado de expressões que deixam um valor na pilha.
                // Controle de fluxo, retorno e atribuições não empilham resultado.
                match expressao {
                    Expressao::Retorno { .. }
                    | Expressao::If { .. }
                    | Expressao::Bloco(_)
                    | Expressao::Match { .. }
                    | Expressao::Try { .. } => {}
                    _ => {
                        self.emitir_instrucao(Instrucao::Pop, 0);
                    }
                }
                Ok(())
            }
            Comando::While { condicao, corpo } => {
                // Marca o início do loop (volta para cá após cada iteração).
                let pos_inicio_loop = self.chunk.codigo.len();

                self.compilar_expressao(condicao)?;
                // Se a condição for falsa, sai do loop.
                let pos_sair = self.emitir_salto(Instrucao::PuloSeFalso);
                // Registra o contexto do laço: `continue` salta para a condição
                // e os saltos `break` são corrigidos no fim do laço.
                self.pilha_lacos.push((Vec::new(), pos_inicio_loop));
                self.compilar_bloco(corpo)?;
                let (saltos_quebra, _) = self.pilha_lacos.pop().expect("contexto de laço balanceado");
                // Salta de volta para o início do loop.
                let pos_volta = self.emitir_salto(Instrucao::Pulo);
                // Deslocamento relativo: do byte após o operando do Pulo até o início do loop.
                let deslocamento_volta = pos_inicio_loop as i64 - (pos_volta as i64 + 2);
                if deslocamento_volta < i16::MIN as i64 || deslocamento_volta > i16::MAX as i64 {
                    return Err(ErroCompilacao::novo(
                        "loop 'while' excede o limite de salto relativo de 16 bits",
                    ));
                }
                let bytes = (deslocamento_volta as i16).to_le_bytes();
                self.chunk.codigo[pos_volta] = bytes[0];
                self.chunk.codigo[pos_volta + 1] = bytes[1];
                // Corrigir o salto de saída (PuloSeFalso) para apontar para depois do Pulo.
                self.corrigir_salto(pos_sair);
                // Corrigir todos os saltos `break` para apontarem para depois do laço.
                for pos in saltos_quebra {
                    self.corrigir_salto(pos);
                }
                Ok(())
            }
            Comando::Loop { corpo } => {
                // Marca o início do loop infinito.
                let pos_inicio_loop = self.chunk.codigo.len();
                // Registra o contexto do laço para `break`/`continue`.
                self.pilha_lacos.push((Vec::new(), pos_inicio_loop));
                self.compilar_bloco(corpo)?;
                let (saltos_quebra, _) = self.pilha_lacos.pop().expect("contexto de laço balanceado");
                // Salta de volta para o início (loop infinito).
                let pos_volta = self.emitir_salto(Instrucao::Pulo);
                // Deslocamento relativo: do byte após o operando do Pulo até o início do loop.
                let deslocamento_volta = pos_inicio_loop as i64 - (pos_volta as i64 + 2);
                if deslocamento_volta < i16::MIN as i64 || deslocamento_volta > i16::MAX as i64 {
                    return Err(ErroCompilacao::novo(
                        "loop 'loop' excede o limite de salto relativo de 16 bits",
                    ));
                }
                let bytes = (deslocamento_volta as i16).to_le_bytes();
                self.chunk.codigo[pos_volta] = bytes[0];
                self.chunk.codigo[pos_volta + 1] = bytes[1];
                // Corrigir todos os saltos `break` para apontarem para depois do laço.
                for pos in saltos_quebra {
                    self.corrigir_salto(pos);
                }
                Ok(())
            }
            Comando::Quebra => {
                // `break;`: emite um salto com placeholder; o destino (fim do
                // laço) é corrigido quando o laço termina.
                if self.pilha_lacos.is_empty() {
                    return Err(ErroCompilacao::novo("'break' fora de laço 'while'/'loop'"));
                }
                let pos = self.emitir_salto(Instrucao::Pulo);
                self.pilha_lacos.last_mut().expect("pilha de laços verificada").0.push(pos);
                Ok(())
            }
            Comando::Continuar => {
                // `continue;`: salto de volta para o início do laço (condição no `while`,
                // topo no `loop`).
                if self.pilha_lacos.is_empty() {
                    return Err(ErroCompilacao::novo("'continue' fora de laço 'while'/'loop'"));
                }
                let destino = self.pilha_lacos.last().expect("pilha de laços verificada").1;
                let pos = self.emitir_salto(Instrucao::Pulo);
                // Deslocamento relativo: do byte após o operando do Pulo até o início do laço.
                let deslocamento = destino as i64 - (pos as i64 + 2);
                if deslocamento < i16::MIN as i64 || deslocamento > i16::MAX as i64 {
                    return Err(ErroCompilacao::novo(
                        "'continue' excede o limite de salto relativo de 16 bits",
                    ));
                }
                let bytes = (deslocamento as i16).to_le_bytes();
                self.chunk.codigo[pos] = bytes[0];
                self.chunk.codigo[pos + 1] = bytes[1];
                Ok(())
            }
        }
    }

    fn compilar_expressao(&mut self, expr: &Expressao) -> Result<(), ErroCompilacao> {
        match expr {
            Expressao::Literal(lit) => {
                let indice = match lit {
                    Literal::Inteiro(n) => {
                        self.chunk.adicionar_constante(ValorConstante::Inteiro(*n))
                    }
                    Literal::Flutuante(f) => {
                        self.chunk.adicionar_constante(ValorConstante::Flutuante(*f))
                    }
                    Literal::Booleano(b) => {
                        self.chunk.adicionar_constante(ValorConstante::Booleano(*b))
                    }
                    Literal::Texto(s) => {
                        self.chunk.adicionar_constante(ValorConstante::Texto(s.clone()))
                    }
                    Literal::Caractere(c) => {
                        self.chunk.adicionar_constante(ValorConstante::Inteiro(*c as i64))
                    }
                    Literal::Nulo => {
                        self.chunk.adicionar_constante(ValorConstante::Nulo)
                    }
                };
                self.emitir_instrucao(Instrucao::CarregarConstante, 0);
                self.emitir_byte(indice as u8, 0);
                Ok(())
            }
            Expressao::Identificador(nome) => {
                // Funções built-in (print, println, ler_linha) não precisam ser carregadas como variáveis
                if nome == "print" || nome == "println" || nome == "ler_linha" || nome == "string_para_inteiro" || nome == "inteiro_para_string" || nome == "array_tamanho" || nome == "array_empurrar" || nome == "dormir" {
                    return Ok(());
                }
                // Busca o índice da variável local
                let indice_local = self.variaveis_locais.get(nome).cloned();
                if let Some(indice) = indice_local {
                    self.emitir_instrucao(Instrucao::CarregarLocal, 0);
                    self.emitir_byte(indice as u8, 0);
                } else {
                    // Variável não encontrada localmente, tenta índice 0 (fallback)
                    self.emitir_instrucao(Instrucao::CarregarLocal, 0);
                    self.emitir_byte(0, 0);
                }
                Ok(())
            }
            Expressao::Binario { esquerda, operador, direita } => {
                self.compilar_expressao(esquerda)?;
                self.compilar_expressao(direita)?;
                let instrucao = match operador {
                    OperadorBinario::Mais => Instrucao::Adicionar,
                    OperadorBinario::Menos => Instrucao::Subtrair,
                    OperadorBinario::Vezes => Instrucao::Multiplicar,
                    OperadorBinario::Divisao => Instrucao::Dividir,
                    OperadorBinario::Modulo => Instrucao::Resto,
                    OperadorBinario::Igual => Instrucao::Igual,
                    OperadorBinario::Diferente => Instrucao::Diferente,
                    OperadorBinario::Menor => Instrucao::Menor,
                    OperadorBinario::Maior => Instrucao::Maior,
                    OperadorBinario::MenorIgual => Instrucao::MenorOuIgual,
                    OperadorBinario::MaiorIgual => Instrucao::MaiorOuIgual,
                    OperadorBinario::E => Instrucao::E,
                    OperadorBinario::Ou => Instrucao::Ou,
                };
                self.emitir_instrucao(instrucao, 0);
                Ok(())
            }
            Expressao::Unario { operador, operando } => {
                self.compilar_expressao(operando)?;
                match operador {
                    OperadorUnario::Nao => self.emitir_instrucao(Instrucao::Nao, 0),
                    OperadorUnario::Menos => self.emitir_instrucao(Instrucao::Negar, 0),
                    OperadorUnario::Mais => {} // identidade: mantém o operando na pilha
                    OperadorUnario::Esperar => {
                        // `await futuro`: o futuro está no topo da pilha;
                        // Suspender o desbloqueia/retoma com o valor concluído.
                        self.emitir_instrucao(Instrucao::Suspender, 0);
                    }
                    _ => self.emitir_instrucao(Instrucao::Pop, 0),
                }
                Ok(())
            }
            Expressao::Metodo { objeto, metodo, argumentos } => {
                // Chamada de método `obj.metodo(args)` — dispatch em runtime
                // pela tabela de impls do chunk ("Tipo.metodo" -> função).
                // O objeto (`self`) é empilhado como primeiro argumento.
                self.compilar_expressao(objeto)?;
                for arg in argumentos {
                    self.compilar_expressao(arg)?;
                }
                let idx_nome = self.chunk.adicionar_constante(ValorConstante::Texto(metodo.clone()));
                self.emitir_instrucao(Instrucao::ChamarMetodo, 0);
                self.emitir_byte(idx_nome as u8, 0);
                self.emitir_byte((argumentos.len() + 1) as u8, 0);
                Ok(())
            }
            Expressao::Chamada { funcao, argumentos } => {
                // Funções built-in print/println são tratadas como chamadas nativas
                if let Expressao::Identificador(ref nome) = funcao.as_ref() {
                    if nome == "print" || nome == "println" {
                        for arg in argumentos {
                            self.compilar_expressao(arg)?;
                        }
                        let id_nativa: u8 = if nome == "println" { 1 } else { 0 };
                        self.emitir_instrucao(Instrucao::ChamadaNativa, 0);
                        self.emitir_byte(id_nativa, 0); // 0 = print, 1 = println
                        self.emitir_byte(argumentos.len() as u8, 0);
                        return Ok(());
                    }
                    if nome == "ler_linha" {
                        // ler_linha() não recebe argumentos
                        self.emitir_instrucao(Instrucao::ChamadaNativa, 0);
                        self.emitir_byte(2, 0); // 2 = ler_linha
                        self.emitir_byte(0, 0); // 0 argumentos
                        return Ok(());
                    }
                    if nome == "string_para_inteiro" {
                        for arg in argumentos {
                            self.compilar_expressao(arg)?;
                        }
                        self.emitir_instrucao(Instrucao::ChamadaNativa, 0);
                        self.emitir_byte(3, 0); // 3 = string_para_inteiro
                        self.emitir_byte(1, 0); // 1 argumento
                        return Ok(());
                    }
                    if nome == "inteiro_para_string" {
                        for arg in argumentos {
                            self.compilar_expressao(arg)?;
                        }
                        self.emitir_instrucao(Instrucao::ChamadaNativa, 0);
                        self.emitir_byte(4, 0); // 4 = inteiro_para_string
                        self.emitir_byte(1, 0); // 1 argumento
                        return Ok(());
                    }
                    if nome == "array_tamanho" {
                        for arg in argumentos {
                            self.compilar_expressao(arg)?;
                        }
                        self.emitir_instrucao(Instrucao::ChamadaNativa, 0);
                        self.emitir_byte(5, 0); // 5 = array_tamanho
                        self.emitir_byte(1, 0); // 1 argumento
                        return Ok(());
                    }
                    if nome == "array_empurrar" {
                        for arg in argumentos {
                            self.compilar_expressao(arg)?;
                        }
                        self.emitir_instrucao(Instrucao::ChamadaNativa, 0);
                        self.emitir_byte(6, 0); // 6 = array_empurrar
                        self.emitir_byte(2, 0); // 2 argumentos
                        return Ok(());
                    }
                    if nome == "dormir" {
                        for arg in argumentos {
                            self.compilar_expressao(arg)?;
                        }
                        self.emitir_instrucao(Instrucao::ChamadaNativa, 0);
                        self.emitir_byte(7, 0); // 7 = dormir
                        self.emitir_byte(1, 0); // 1 argumento
                        return Ok(());
                    }
                    if nome == "send" {
                        // send(canal, valor)
                        for arg in argumentos {
                            self.compilar_expressao(arg)?;
                        }
                        self.emitir_instrucao(Instrucao::CanalEnviar, 0);
                        return Ok(());
                    }
                    if nome == "recv" {
                        // recv(canal)
                        for arg in argumentos {
                            self.compilar_expressao(arg)?;
                        }
                        self.emitir_instrucao(Instrucao::CanalReceber, 0);
                        return Ok(());
                    }
                    if nome == "canal_novo" {
                        // canal_novo() - cria canal sem buffer
                        self.emitir_instrucao(Instrucao::CanalNovo, 0);
                        self.emitir_byte(0, 0); // capacidade 0 (síncrono)
                        return Ok(());
                    }
                }

                // Empilha os argumentos da esquerda para a direita
                for arg in argumentos {
                    self.compilar_expressao(arg)?;
                }

                // Busca o índice da função na tabela de símbolos
                if let Expressao::Identificador(ref nome) = funcao.as_ref() {
                    if let Some(pos) = self.tabela_simbolos.iter().position(|s| s.nome == *nome) {
                        let simbolo = &self.tabela_simbolos[pos];
                        if let Some(indice_externo) = simbolo.indice_externo {
                            // Chamada FFI: índice em Chunk::funcoes_externas + nº de args.
                            self.emitir_instrucao(Instrucao::ChamadaExterna, 0);
                            self.emitir_byte(indice_externo as u8, 0);
                            self.emitir_byte(argumentos.len() as u8, 0);
                        } else if simbolo.eh_async {
                            // Chamada de função async: cria corrotina + futuro.
                            // O resultado é um Valor::Futuro; use `await` para obtê-lo.
                            self.emitir_instrucao(Instrucao::ChamarAsync, 0);
                            self.emitir_byte(pos as u8, 0); // índice da função na tabela
                            self.emitir_byte(argumentos.len() as u8, 0); // número de argumentos
                        } else {
                            // Chamada de função normal
                            self.emitir_instrucao(Instrucao::ChamarFuncao, 0);
                            self.emitir_byte(pos as u8, 0); // índice da função na tabela
                            self.emitir_byte(argumentos.len() as u8, 0); // número de argumentos
                        }
                    } else {
                        return Err(ErroCompilacao::novo(&format!(
                            "Função '{}' não encontrada na tabela de símbolos", nome
                        )));
                    }
                } else {
                    return Err(ErroCompilacao::novo("Chamada de função não é um identificador"));
                }
                Ok(())
            }
            Expressao::If { condicao, entao, senao } => {
                self.compilar_expressao(condicao)?;
                let pos_pulo_se_falso = self.emitir_salto(Instrucao::PuloSeFalso);
                self.compilar_bloco(entao)?;
                let pos_pulo_final = match senao {
                    Some(_) => Some(self.emitir_salto(Instrucao::Pulo)),
                    None => None,
                };
                self.corrigir_salto(pos_pulo_se_falso);
                if let Some(senao) = senao {
                    self.compilar_bloco(senao)?;
                    if let Some(pos) = pos_pulo_final {
                        self.corrigir_salto(pos);
                    }
                }
                Ok(())
            }
            Expressao::Bloco(bloco) => self.compilar_bloco(bloco),
            Expressao::Match { expressao, ramos } => {
                // Compilar a expressão de match (deixa o valor na pilha)
                self.compilar_expressao(expressao)?;

                let n_ramos = ramos.len();
                for (i, ramo) in ramos.iter().enumerate() {
                    // Verificar padrão
                    match &ramo.padrao {
                        Pattern::Literal(Literal::Inteiro(n)) => {
                            // Duplica o valor para comparação (exceto se for o último ramo com curinga)
                            self.emitir_instrucao(Instrucao::Dup, 0);
                            // Empurra o literal do padrão
                            let indice_const = self.chunk.adicionar_constante(ValorConstante::Inteiro(*n));
                            self.emitir_instrucao(Instrucao::CarregarConstante, 0);
                            self.emitir_byte(indice_const as u8, 0);
                            // Compara
                            self.emitir_instrucao(Instrucao::Igual, 0);
                        }
                        Pattern::Curinga => {
                            // Curinga sempre corresponde, não precisa de verificação
                        }
                        Pattern::Identificador(nome) => {
                            // Duplica o valor e armazena na variável local
                            self.emitir_instrucao(Instrucao::Dup, 0);
                            // Registra a variável se ainda não existe
                            let indice = match self.variaveis_locais.get(nome) {
                                Some(&idx) => idx,
                                None => {
                                    let idx = self.contador_locais;
                                    self.variaveis_locais.insert(nome.clone(), idx);
                                    self.contador_locais += 1;
                                    idx
                                }
                            };
                            self.emitir_instrucao(Instrucao::ArmazenarLocal, 0);
                            self.emitir_byte(indice as u8, 0);
                        }
                        _ => {
                            return Err(ErroCompilacao::novo(
                                "Padrão de match não suportado nesta versão",
                            ));
                        }
                    }

                    // Se não for curinga, pular o corpo se não corresponder
                    if !matches!(ramo.padrao, Pattern::Curinga) {
                        let pos_pulo_se_falso = self.emitir_salto(Instrucao::PuloSeFalso);
                        // Compilar corpo do ramo
                        self.compilar_expressao(&ramo.corpo)?;
                        // Pular para o fim (se não for o último ramo)
                        if i < n_ramos - 1 {
                            let pos_pulo_fim = self.emitir_salto(Instrucao::Pulo);
                            // Corrigir PuloSeFalso para apontar após o Pulo
                            self.corrigir_salto(pos_pulo_se_falso);
                            // Corrigir Pulo para apontar para o fim (será corrigido depois)
                            self.pendentes_salto.push((pos_pulo_fim, "fim_match".to_string()));
                        } else {
                            // Último ramo: corrigir PuloSeFalso para apontar após o corpo
                            self.corrigir_salto(pos_pulo_se_falso);
                        }
                    } else {
                        // Curinga: apenas compilar o corpo
                        self.compilar_expressao(&ramo.corpo)?;
                    }
                }

                // Corrigir todos os saltos pendentes para o fim do match
                let fim_match = self.chunk.codigo.len();
                for (pos, _label) in self.pendentes_salto.iter() {
                    // O deslocamento é relativo ao byte após o operando
                    let deslocamento = fim_match as i64 - (*pos as i64 + 2);
                    if deslocamento < i16::MIN as i64 || deslocamento > i16::MAX as i64 {
                        return Err(ErroCompilacao::novo(
                            "Salto de match excede o limite de 16 bits",
                        ));
                    }
                    let bytes = (deslocamento as i16).to_le_bytes();
                    self.chunk.codigo[*pos] = bytes[0];
                    self.chunk.codigo[*pos + 1] = bytes[1];
                }
                self.pendentes_salto.clear();

                Ok(())
            }
            Expressao::Try { bloco, tratamentos, senao } => {
                // Estrutura (v0.8.0 — captura real de erros em runtime):
                //   Tentar <ip_handler_lo> <ip_handler_hi>  ; registra handler + marca da pilha
                //   <corpo do try>
                //   Pulo <pos_limpar>     ; sucesso: vai para a limpeza
                //   Tratar:               ; = ip_handler (a VM salta aqui em erro,
                //                         ;   com a mensagem no topo da pilha)
                //     <vincula `e` a local | descarta mensagem>
                //     <corpo do handler>
                //     Pulo <fim>
                //   [sem handlers: Tratar + Pop + <senao> + Pulo <fim>]
                //   LimparTentar:         ; = pos_limpar (remove o handler do try)
                // Fim:

                // Emitir Tentar com placeholder para o IP do handler (será corrigido depois)
                self.emitir_instrucao(Instrucao::Tentar, 0);
                let pos_ip_handler = self.chunk.codigo.len();
                self.emitir_byte(0x00, 0); // Placeholder byte baixo
                self.emitir_byte(0x00, 0); // Placeholder byte alto
                // Registra a posição para correção do deslocamento do Pulo inicial.
                self.posicoes_tentar.push(pos_ip_handler);

                // Compilar o corpo do try
                self.compilar_bloco(bloco)?;

                // Em sucesso, pular os handlers até a limpeza (LimparTentar).
                let pos_pulo_sucesso = self.emitir_salto(Instrucao::Pulo);

                // Handlers (Tratar)
                let ip_handler = self.chunk.codigo.len();
                let mut saltos_handlers: Vec<usize> = Vec::new();
                if !tratamentos.is_empty() {
                    for (padrao, handler_bloco) in tratamentos {
                        self.emitir_instrucao(Instrucao::Tratar, 0);
                        match padrao {
                            Pattern::Identificador(nome) => {
                                // Vincula a mensagem de erro (no topo da pilha) a uma
                                // variável local acessível no corpo do handler.
                                let slot = self.contador_locais;
                                self.contador_locais += 1;
                                self.variaveis_locais.insert(nome.clone(), slot);
                                self.emitir_instrucao(Instrucao::ArmazenarLocal, 0);
                                self.emitir_byte(slot as u8, 0);
                                self.compilar_bloco(handler_bloco)?;
                                self.variaveis_locais.remove(nome);
                            }
                            _ => {
                                // Curinga ou literal: descarta a mensagem.
                                self.emitir_instrucao(Instrucao::Pop, 0);
                                self.compilar_bloco(handler_bloco)?;
                            }
                        }
                        // Pular para o fim após o handler (corrigido no final).
                        let pos = self.emitir_salto(Instrucao::Pulo);
                        saltos_handlers.push(pos);
                    }
                } else if let Some(senao_bloco) = senao {
                    // Sem handlers: em erro, descarta a mensagem e executa `senao`
                    // como fallback.
                    self.emitir_instrucao(Instrucao::Tratar, 0);
                    self.emitir_instrucao(Instrucao::Pop, 0);
                    self.compilar_bloco(senao_bloco)?;
                    let pos = self.emitir_salto(Instrucao::Pulo);
                    saltos_handlers.push(pos);
                }

                // Limpeza do sucesso: remove o handler registrado pelo Tentar
                // e cai de falls-through para o fim.
                let pos_limpar = self.chunk.codigo.len();
                self.emitir_instrucao(Instrucao::LimparTentar, 0);
                let fim = self.chunk.codigo.len();

                // Corrigir o salto de sucesso para cair no LimparTentar.
                self.corrigir_salto_para(pos_pulo_sucesso, pos_limpar)?;
                // Corrigir os saltos dos handlers para o fim (depois do LimparTentar).
                for pos in saltos_handlers {
                    self.corrigir_salto_para(pos, fim)?;
                }

                // Corrigir o IP do handler no Tentar (ainda no deslocamento pré-Pulo;
                // `compilar` aplica o +3 final em `posicoes_tentar`).
                let ip_handler_lo = (ip_handler & 0xFF) as u8;
                let ip_handler_hi = ((ip_handler >> 8) & 0xFF) as u8;
                self.chunk.codigo[pos_ip_handler] = ip_handler_lo;
                self.chunk.codigo[pos_ip_handler + 1] = ip_handler_hi;

                Ok(())
            }
            Expressao::PropagarErro(inner) => {
                // Compila o valor; a VM verifica se é Nulo (erro capturável)
                // ou o repassa sem alteração.
                self.compilar_expressao(inner)?;
                self.emitir_instrucao(Instrucao::PropagarErro, 0);
                Ok(())
            }
            Expressao::ConstrucaoEstrutura { nome, campos } => {
                // O nome do tipo vai para a pilha primeiro: a VM o registra
                // na estrutura (Valor::Estrutura) para o dispatch de métodos
                // em runtime (ChamarMetodo).
                let idx_tipo = self.chunk.adicionar_constante(ValorConstante::Texto(nome.clone()));
                self.emitir_instrucao(Instrucao::CarregarConstante, 0);
                self.emitir_byte(idx_tipo as u8, 0);
                for (nome_campo, valor) in campos {
                    // Empurra o nome do campo como constante de string
                    let indice_nome = self.chunk.adicionar_constante(ValorConstante::Texto(nome_campo.clone()));
                    self.emitir_instrucao(Instrucao::CarregarConstante, 0);
                    self.emitir_byte(indice_nome as u8, 0);
                    // Empurra o valor do campo
                    self.compilar_expressao(valor)?;
                }
                self.emitir_instrucao(Instrucao::CriarEstrutura, 0);
                self.emitir_byte(campos.len() as u8, 0);
                Ok(())
            }
            Expressao::ConstrucaoArray { elementos } => {
                for elem in elementos {
                    self.compilar_expressao(elem)?;
                }
                self.emitir_instrucao(Instrucao::CriarArray, 0);
                self.emitir_byte(elementos.len() as u8, 0);
                Ok(())
            }
            Expressao::Campo { objeto, campo } => {
                self.compilar_expressao(objeto)?;
                // Empurra o nome do campo como constante de string
                let indice_campo = self.chunk.adicionar_constante(ValorConstante::Texto(campo.clone()));
                self.emitir_instrucao(Instrucao::AcessoCampo, 0);
                self.emitir_byte(indice_campo as u8, 0);
                Ok(())
            }
            Expressao::Indexacao { objeto, indice } => {
                self.compilar_expressao(objeto)?;
                self.compilar_expressao(indice)?;
                self.emitir_instrucao(Instrucao::Indice, 0);
                Ok(())
            }
            Expressao::Atribuicao { alvo, valor } => {
                let indice = self.variaveis_locais.get(alvo).cloned().ok_or_else(|| {
                    ErroCompilacao::novo(&format!(
                        "Variável '{}' não encontrada para atribuição",
                        alvo
                    ))
                })?;
                self.compilar_expressao(valor)?;
                self.emitir_instrucao(Instrucao::ArmazenarLocal, 0);
                self.emitir_byte(indice as u8, 0);
                // Atribuição é expressão: deixa o valor armazenado na pilha.
                self.emitir_instrucao(Instrucao::CarregarLocal, 0);
                self.emitir_byte(indice as u8, 0);
                Ok(())
            }
            Expressao::AtribuicaoComposta { alvo, operador, valor } => {
                let indice = self.variaveis_locais.get(alvo).cloned().ok_or_else(|| {
                    ErroCompilacao::novo(&format!(
                        "Variável '{}' não encontrada para atribuição",
                        alvo
                    ))
                })?;
                self.emitir_instrucao(Instrucao::CarregarLocal, 0);
                self.emitir_byte(indice as u8, 0);
                self.compilar_expressao(valor)?;
                let instrucao = match operador {
                    OperadorBinario::Mais => Instrucao::Adicionar,
                    OperadorBinario::Menos => Instrucao::Subtrair,
                    OperadorBinario::Vezes => Instrucao::Multiplicar,
                    OperadorBinario::Divisao => Instrucao::Dividir,
                    OperadorBinario::Modulo => Instrucao::Resto,
                    outro => {
                        return Err(ErroCompilacao::novo(&format!(
                            "Operador {:?} não suportado em atribuição composta",
                            outro
                        )))
                    }
                };
                self.emitir_instrucao(instrucao, 0);
                self.emitir_instrucao(Instrucao::ArmazenarLocal, 0);
                self.emitir_byte(indice as u8, 0);
                self.emitir_instrucao(Instrucao::CarregarLocal, 0);
                self.emitir_byte(indice as u8, 0);
                Ok(())
            }
            Expressao::Retorno { valor } => {
                if let Some(v) = valor {
                    self.compilar_expressao(v)?;
                    self.emitir_instrucao(Instrucao::RetornarFuncao, 0);
                } else {
                    self.emitir_instrucao(Instrucao::RetornarFuncao, 0);
                }
                Ok(())
            }
            Expressao::Esperar(operando) => {
                // await futuro: o futuro deve estar na pilha antes de Suspender
                self.compilar_expressao(operando)?;
                self.emitir_instrucao(Instrucao::Suspender, 0);
                Ok(())
            }
            Expressao::EnviarCanal(expressao_canal) => {
                // send(canal, valor): precisamos do canal e valor na pilha
                // A expressão unária send(recv) é simplificada - o valor vem da pilha
                self.compilar_expressao(expressao_canal)?;
                self.emitir_instrucao(Instrucao::CanalEnviar, 0);
                Ok(())
            }
            Expressao::ReceberCanal(expressao_canal) => {
                // recv(canal): o canal deve estar na pilha antes de CanalReceber
                self.compilar_expressao(expressao_canal)?;
                self.emitir_instrucao(Instrucao::CanalReceber, 0);
                Ok(())
            }
            _ => Err(ErroCompilacao::novo("Expressão não suportada pelo compilador nesta versão")),
        }
    }

    // --------- Helpers de emissão ---------

    fn emitir_instrucao(&mut self, instrucao: Instrucao, linha: usize) {
        let opcode = instrucao_para_opcode(&instrucao);
        self.chunk.escrever(opcode as u8, linha);
    }

    fn emitir_byte(&mut self, byte: u8, linha: usize) {
        self.chunk.escrever(byte, linha);
    }

    fn emitir_salto(&mut self, instrucao: Instrucao) -> usize {
        self.emitir_instrucao(instrucao, 0);
        self.emitir_byte(0xFF, 0); // placeholder para endereço baixo
        self.emitir_byte(0xFF, 0); // placeholder para endereço alto (16 bits)
        self.chunk.codigo.len() - 2 // retorna posição do placeholder
    }

    fn corrigir_salto(&mut self, posicao: usize) {
        // O salto é relativo ao byte seguinte ao operando de 16 bits.
        let proxima_instrucao = posicao + 2;
        let alvo = self.chunk.codigo.len() as i64;
        let deslocamento = alvo - proxima_instrucao as i64;
        if deslocamento < i16::MIN as i64 || deslocamento > i16::MAX as i64 {
            let nulo = 0u16.to_le_bytes();
            self.chunk.codigo[posicao] = nulo[0];
            self.chunk.codigo[posicao + 1] = nulo[1];
            return;
        }
        let bytes = (deslocamento as i16).to_le_bytes();
        self.chunk.codigo[posicao] = bytes[0];
        self.chunk.codigo[posicao + 1] = bytes[1];
    }

    /// Corrige um salto de 16 bits para apontar a um endereço absoluto arbitrário
    /// (frente ou trás), usado pelos saltos de `try/handle`.
    fn corrigir_salto_para(&mut self, posicao: usize, alvo: usize) -> Result<(), ErroCompilacao> {
        let proxima_instrucao = posicao + 2;
        let deslocamento = alvo as i64 - proxima_instrucao as i64;
        if deslocamento < i16::MIN as i64 || deslocamento > i16::MAX as i64 {
            return Err(ErroCompilacao::novo(
                "salto de 'try/handle' excede o limite de 16 bits",
            ));
        }
        let bytes = (deslocamento as i16).to_le_bytes();
        self.chunk.codigo[posicao] = bytes[0];
        self.chunk.codigo[posicao + 1] = bytes[1];
        Ok(())
    }
}

fn instrucao_para_opcode(instrucao: &Instrucao) -> Opcode {
    match instrucao {
        Instrucao::CarregarConstante => Opcode::CarregarConstante,
        Instrucao::CarregarLocal => Opcode::CarregarLocal,
        Instrucao::ArmazenarLocal => Opcode::ArmazenarLocal,
        Instrucao::CarregarGlobal => Opcode::CarregarGlobal,
        Instrucao::ArmazenarGlobal => Opcode::ArmazenarGlobal,
        Instrucao::Pop => Opcode::Pop,
        Instrucao::Dup => Opcode::Dup,
        Instrucao::Adicionar => Opcode::Adicionar,
        Instrucao::Subtrair => Opcode::Subtrair,
        Instrucao::Multiplicar => Opcode::Multiplicar,
        Instrucao::Dividir => Opcode::Dividir,
        Instrucao::Resto => Opcode::Resto,
        Instrucao::Negar => Opcode::Negar,
        Instrucao::Nao => Opcode::Nao,
        Instrucao::E => Opcode::E,
        Instrucao::Ou => Opcode::Ou,
        Instrucao::Igual => Opcode::Igual,
        Instrucao::Diferente => Opcode::Diferente,
        Instrucao::Menor => Opcode::Menor,
        Instrucao::Maior => Opcode::Maior,
        Instrucao::MenorOuIgual => Opcode::MenorOuIgual,
        Instrucao::MaiorOuIgual => Opcode::MaiorOuIgual,
        Instrucao::Pulo => Opcode::Pulo,
        Instrucao::PuloSeFalso => Opcode::PuloSeFalso,
        Instrucao::ChamarFuncao => Opcode::ChamarFuncao,
        Instrucao::RetornarFuncao => Opcode::RetornarFuncao,
        Instrucao::CriarArray => Opcode::CriarArray,
        Instrucao::Indice => Opcode::Indice,
        Instrucao::AtribuirIndice => Opcode::AtribuirIndice,
        Instrucao::CriarEstrutura => Opcode::CriarEstrutura,
        Instrucao::AcessoCampo => Opcode::AcessoCampo,
        Instrucao::AtribuirCampo => Opcode::AtribuirCampo,
        Instrucao::CriarFechamento => Opcode::CriarFechamento,
        Instrucao::FecharUpvalue => Opcode::FecharUpvalue,
        Instrucao::CanalNovo => Opcode::CanalNovo,
        Instrucao::CanalEnviar => Opcode::CanalEnviar,
        Instrucao::CanalReceber => Opcode::CanalReceber,
        Instrucao::CriarFuturo => Opcode::CriarFuturo,
        Instrucao::Suspender => Opcode::Suspender,
        Instrucao::Resumir => Opcode::Resumir,
        Instrucao::ChamarAsync => Opcode::ChamarAsync,
        Instrucao::ChamarMetodo => Opcode::ChamarMetodo,
        Instrucao::Tentar => Opcode::Tentar,
        Instrucao::Tratar => Opcode::Tratar,
        Instrucao::PropagarErro => Opcode::PropagarErro,
        Instrucao::LimparTentar => Opcode::LimparTentar,
        Instrucao::ChamadaNativa => Opcode::ChamadaNativa,
        Instrucao::ChamadaExterna => Opcode::ChamadaExterna,
        Instrucao::Fim => Opcode::Fim,
    }
}
