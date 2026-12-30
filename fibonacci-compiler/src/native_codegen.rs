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
use crate::native_asm::{Cond, Emissor, Fixup, Reg};
use std::collections::HashMap;
use std::fs;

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
}

#[derive(Debug, Clone)]
struct ExternoNativo {
    nome: String,
}

#[derive(Debug, Clone)]
struct VarLocal {
    slot: usize,
    categoria: Categoria,
}

/// Gerador de código nativo x86_64 + empacotador ELF64.
pub struct NativeCodegen {
    emissor: Emissor,
    rodata: Vec<u8>,
    strings: HashMap<String, usize>,
    dados: Vec<u8>,
    tamanho_bss: u64,
    funcoes: HashMap<String, Assinatura>,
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
}

impl NativeCodegen {
    pub fn novo() -> Self {
        Self {
            emissor: Emissor::novo(),
            rodata: Vec::new(),
            strings: HashMap::new(),
            dados: Vec::new(),
            tamanho_bss: 0,
            funcoes: HashMap::new(),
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
        }
    }

    // --------- API pública ---------

    /// Compila todas as declarações de nível superior e finaliza o módulo
    /// (rotinas nativas, `_start` e stubs PLT).
    pub fn compilar_programa(&mut self, declaracoes: &[Declaracao]) -> Result<(), String> {
        if self.finalizado {
            return Err("compilador nativo já foi finalizado".to_string());
        }

        // Primeira passagem: assinaturas de funções internas e externas.
        for decl in declaracoes {
            match decl {
                Declaracao::Funcao { nome, parametros, retorno, .. } => {
                    Self::validar_nome_funcao(nome)?;
                    let tipo_ret = retorno
                        .clone()
                        .unwrap_or(Tipo::Primitivo(TipoPrimitivo::Unidade));
                    categoria_do_tipo(&tipo_ret)?;
                    for (_, t) in parametros {
                        categoria_do_tipo(t)?;
                    }
                    self.funcoes.insert(
                        nome.clone(),
                        Assinatura {
                            params: parametros.iter().map(|(_, t)| t.clone()).collect(),
                            retorno: tipo_ret,
                            variadica: false,
                            externa: false,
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
                        },
                    );
                }
                Declaracao::VariavelGlobal { nome, .. }
                | Declaracao::Constante { nome, .. } => {
                    return Err(format!(
                        "declaração global '{}' não é suportada em código nativo (v0.5.3)",
                        nome
                    ));
                }
                Declaracao::Importacao { .. }
                | Declaracao::Estrutura { .. }
                | Declaracao::Enumeracao { .. }
                | Declaracao::TipoAlias { .. }
                | Declaracao::Trait { .. }
                | Declaracao::Impl { .. } => {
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

        // Segunda passagem: compila o corpo das funções internas.
        for decl in declaracoes {
            if let Declaracao::Funcao { nome, parametros, corpo, retorno, .. } = decl {
                if self.funcoes_definidas.iter().any(|n| n == nome) {
                    return Err(format!("função '{}' declarada mais de uma vez", nome));
                }
                self.compilar_funcao(nome, parametros, corpo, retorno.as_ref())?;
            }
        }

        self.finalizar()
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

        self.emitir_rotinas_auxiliares();
        self.emitir_start();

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
        let cat_ret = categoria_do_tipo(&tipo_ret)?;
        let rotulo_ret = format!("__ret_{}", nome);

        self.emissor.rotulo(nome);
        self.funcoes_definidas.push(nome.to_string());

        // Prólogo: push rbp; mov rbp, rsp; sub rsp, <frame> (frame corrigido depois).
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x81, 0xEC]);
        let pos_frame = self.emissor.len();
        self.emissor.u32_le(0);

        self.escopos.clear();
        self.escopos.push(HashMap::new());
        self.slot_atual = 0;
        self.max_slots = 0;
        self.rotulo_retorno = rotulo_ret.clone();
        self.cat_retorno = cat_ret;

        // Copia parâmetros dos registradores da ABI para slots locais.
        let mut ig = 0usize;
        let mut ix = 0usize;
        for (nome_param, tipo_param) in parametros {
            let cat = categoria_do_tipo(tipo_param)?;
            let slot = self.novo_slot();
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
            self.escopos.last_mut().unwrap().insert(
                nome_param.clone(),
                VarLocal { slot, categoria: cat },
            );
        }

        self.compilar_bloco(corpo)?;

        // Retorno padrão caso o corpo não termine em `return`.
        if self.cat_retorno.eh_float() {
            self.emissor.xorpd(0, 0);
        } else {
            self.emissor.xor_reg_reg(Reg::Rax, Reg::Rax);
        }
        self.emissor.rotulo(&rotulo_ret);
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
                let categoria = self.compilar_expressao(valor)?;
                let categoria_final = if let Some(t) = tipo {
                    let esperada = categoria_do_tipo(t)?;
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
                self.armazenar_slot(slot, categoria);
                self.escopos
                    .last_mut()
                    .ok_or_else(|| "escopo local ausente".to_string())?
                    .insert(
                        nome.clone(),
                        VarLocal { slot, categoria: categoria_final },
                    );
                Ok(categoria_final)
            }
            Comando::Expressao(expr) => self.compilar_expressao(expr),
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

    // --------- Expressões ---------

    fn compilar_expressao(&mut self, expr: &Expressao) -> Result<Categoria, String> {
        match expr {
            Expressao::Literal(lit) => self.carregar_literal(lit),
            Expressao::Identificador(nome) => {
                if let Some(var) = self.resolver_variavel(nome) {
                    self.carregar_slot(var.slot, var.categoria);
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
                let nome = match funcao.as_ref() {
                    Expressao::Identificador(n) => n.clone(),
                    _ => return Err("chamada indireta não suportada em código nativo".to_string()),
                };
                self.compilar_chamada(&nome, argumentos)
            }
            Expressao::Binario { esquerda, operador, direita } => {
                self.compilar_binario(esquerda, *operador, direita)
            }
            Expressao::Unario { operador, operando } => self.compilar_unario(*operador, operando),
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
                self.armazenar_slot(var.slot, categoria);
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
                self.armazenar_slot(var.slot, categoria);
                Ok(var.categoria)
            }
            Expressao::If { condicao, entao, senao } => {
                self.compilar_if(condicao, entao, senao.as_ref())
            }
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
                return Err("print/println de valor Unit não é suportado no código nativo".to_string());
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
                Some(t) => Some((t.clone(), categoria_do_tipo(t)?)),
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
            outro => {
                return Err(format!("retorno de tipo {:?} não suportado nativamente", outro));
            }
        }
        categoria_do_tipo(tipo)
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
                    self.emissor.cqo();
                    self.emissor.idiv_reg(Reg::Rcx);
                    resultado = Categoria::Inteiro;
                }
                OperadorBinario::Modulo => {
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

    // --------- Rotinas nativas (syscalls Linux diretas) ---------

    fn rotulo_auxiliar(&mut self, nome: &str) {
        self.emissor.rotulo(nome);
        self.rotinas_auxiliares.push(nome.to_string());
    }

    fn emitir_rotinas_auxiliares(&mut self) {
        self.emitir_rotina_print_int();
        self.emitir_rotina_print_string();
        self.emitir_rotina_print_char();
        self.emitir_rotina_print_newline();
        self.emitir_rotina_print_bool();
        self.emitir_rotina_print_float();
        self.emitir_rotina_sys_write();
        self.emitir_rotina_sys_read();
        self.emitir_rotina_sys_exit();
        self.emitir_rotina_sys_open();
        self.emitir_rotina_sys_close();
        self.emitir_rotina_sys_mmap();
        self.emitir_rotina_sys_munmap();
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
        self.emissor.mov_reg_imm32(Reg::Rax, 1); // sys_write
        self.emissor.mov_reg_imm32(Reg::Rdi, 1); // stdout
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
        self.emissor.mov_reg_imm32(Reg::Rax, 1);
        self.emissor.mov_reg_imm32(Reg::Rdi, 1);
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
        self.emissor.mov_reg_imm32(Reg::Rax, 1);
        self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        self.emissor.mov_reg_imm32(Reg::Rdx, 1);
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
        self.emissor.mov_reg_imm32(Reg::Rax, 1);
        self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        self.emissor.mov_reg_imm32(Reg::Rdx, 1);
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
        self.emissor.push(Reg::Rbp);
        self.emissor.mov_reg_reg(Reg::Rbp, Reg::Rsp);
        self.emissor.bytes(&[0x48, 0x83, 0xEC, 0x30]); // sub rsp, 48
        // Layout: [rbp-8]=abs(x), [rbp-16]=parte inteira, [rbp-24]=fração,
        // [rbp-38..-33]=buffer de 6 dígitos.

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

        self.emissor.jcc_alvo(Cond::Ne, &rot_normal);

        // Valores especiais (expoente todo 1).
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
        self.emitir_string_ptr(Reg::Rax, "nan");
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

        // Fração arredondada para 6 casas: floor(frac*1e6 + 0.5).
        self.emissor.mov_reg_imm64(Reg::Rax, 1_000_000.0f64.to_bits());
        self.emissor.movq_xmm_reg(1, Reg::Rax);
        self.emissor.mulsd(0, 1);
        self.emissor.mov_reg_imm64(Reg::Rax, 0.5f64.to_bits());
        self.emissor.movq_xmm_reg(1, Reg::Rax);
        self.emissor.addsd(0, 1);
        self.emissor.cvttsd2si(Reg::Rcx, 0);
        self.emissor.cmp_reg_imm32(Reg::Rcx, 1_000_000);
        self.emissor.jcc_alvo(Cond::Ne, &rot_sem_carry);
        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -16);
        self.emissor.inc_reg(Reg::Rax);
        self.emissor.mov_mem_reg(Reg::Rbp, -16, Reg::Rax);
        self.emissor.xor_reg_reg(Reg::Rcx, Reg::Rcx);
        self.emissor.rotulo(&rot_sem_carry);
        self.emissor.mov_mem_reg(Reg::Rbp, -24, Reg::Rcx);

        // Imprime parte inteira, ponto e 6 dígitos da fração.
        self.emissor.mov_reg_mem(Reg::Rdi, Reg::Rbp, -16);
        self.emissor.call_alvo("_print_int");
        self.emissor.mov_reg_imm32(Reg::Rdi, b'.' as u32);
        self.emissor.call_alvo("_print_char");

        self.emissor.mov_reg_mem(Reg::Rax, Reg::Rbp, -24);
        self.emissor.mov_reg_imm32(Reg::R10, 10);
        self.emissor.lea(Reg::Rsi, Reg::Rbp, -32);
        self.emissor.mov_reg_imm32(Reg::Rcx, 6);
        self.emissor.rotulo(&rot_frac_loop);
        self.emissor.xor_reg_reg(Reg::Rdx, Reg::Rdx);
        self.emissor.div_reg(Reg::R10);
        self.emissor.add_reg8_imm8(Reg::Rdx, b'0');
        self.emissor.dec_reg(Reg::Rsi);
        self.emissor.mov_mem8_reg(Reg::Rsi, 0, Reg::Rdx);
        self.emissor.dec_reg(Reg::Rcx);
        self.emissor.jcc_alvo(Cond::Ne, &rot_frac_loop);

        self.emissor.mov_reg_imm32(Reg::Rdx, 6);
        self.emissor.mov_reg_imm32(Reg::Rax, 1);
        self.emissor.mov_reg_imm32(Reg::Rdi, 1);
        self.emissor.syscall();
        self.emissor.leave();
        self.emissor.ret();
    }

    fn emitir_wrapper_syscall(&mut self, nome: &str, numero: u32) {
        self.rotulo_auxiliar(nome);
        self.emissor.mov_reg_imm32(Reg::Rax, numero);
        self.emissor.syscall();
        self.emissor.ret();
    }

    fn emitir_rotina_sys_write(&mut self) {
        self.emitir_wrapper_syscall("_sys_write", 1);
    }
    fn emitir_rotina_sys_read(&mut self) {
        self.emitir_wrapper_syscall("_sys_read", 0);
    }
    fn emitir_rotina_sys_exit(&mut self) {
        self.emitir_wrapper_syscall("_sys_exit", 60);
    }
    fn emitir_rotina_sys_open(&mut self) {
        self.emitir_wrapper_syscall("_sys_open", 2);
    }
    fn emitir_rotina_sys_close(&mut self) {
        self.emitir_wrapper_syscall("_sys_close", 3);
    }
    fn emitir_rotina_sys_mmap(&mut self) {
        self.emitir_wrapper_syscall("_sys_mmap", 9);
    }
    fn emitir_rotina_sys_munmap(&mut self) {
        self.emitir_wrapper_syscall("_sys_munmap", 11);
    }

    /// `_start`: ponto de entrada ELF. Alinha a pilha, chama `main` e encerra
    /// com `exit(60)` usando o valor de retorno como código de saída.
    fn emitir_start(&mut self) {
        self.emissor.rotulo("_start");
        self.emissor.xor_reg_reg(Reg::Rbp, Reg::Rbp);
        self.emissor.bytes(&[0x48, 0x83, 0xE4, 0xF0]); // and rsp, -16
        self.emissor.call_alvo("main");
        self.emissor.mov_reg_reg(Reg::Rdi, Reg::Rax);
        self.emissor.mov_reg_imm32(Reg::Rax, 60);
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
    pub fn para_elf64(&self, _entrada: &str) -> Result<Vec<u8>, String> {
        if !self.finalizado {
            return Err("gerador nativo não finalizado: chame compilar_programa/finalizar antes".to_string());
        }

        let n_ext = self.externas.len();
        let dinamico = n_ext > 0;
        let n_phdr: usize = if dinamico { 6 } else { 4 };
        let text_len = self.emissor.len();
        let plt_len = self.plt.len();
        let rodata_len = self.rodata.len();
        let data_len = self.dados.len();
        let bss_size = self.tamanho_bss as usize;

        // ----- Metadados dinâmicos independentes de endereço -----
        let interp: Vec<u8> = if dinamico {
            b"/lib64/ld-linux-x86-64.so.2\0".to_vec()
        } else {
            Vec::new()
        };

        let mut dynstr = vec![0u8];
        let mut libc_nome_off = 0u32;
        let mut nomes_dynsym_off: Vec<u32> = Vec::new();
        if dinamico {
            libc_nome_off = dynstr.len() as u32;
            dynstr.extend_from_slice(b"libc.so.6\0");
            for ext in &self.externas {
                let off = dynstr.len() as u32;
                dynstr.extend_from_slice(ext.nome.as_bytes());
                dynstr.push(0);
                nomes_dynsym_off.push(off);
            }
        }

        let mut dynsym = Vec::new();
        if dinamico {
            dynsym.extend_from_slice(&[0u8; 24]); // símbolo nulo
            for off_nome in &nomes_dynsym_off {
                escrever_simbolo(&mut dynsym, *off_nome, 0x12, 0, 0, 0, 0);
            }
        }

        // Tabela hash SysV mínima: 1 bucket com todos os símbolos encadeados.
        let mut hash_bytes = Vec::new();
        if dinamico {
            hash_bytes.extend_from_slice(&1u32.to_le_bytes()); // nbucket
            hash_bytes.extend_from_slice(&((n_ext + 1) as u32).to_le_bytes()); // nchain
            hash_bytes.extend_from_slice(&1u32.to_le_bytes()); // bucket[0] = símbolo 1
            hash_bytes.extend_from_slice(&0u32.to_le_bytes()); // chain[0]
            for i in 1..=n_ext {
                let prox = if i < n_ext { (i + 1) as u32 } else { 0 };
                hash_bytes.extend_from_slice(&prox.to_le_bytes());
            }
        }

        // ----- Layout do arquivo -----
        let mut cursor = 64 + n_phdr * 56;

        let off_interp = if dinamico {
            let x = cursor;
            cursor += interp.len();
            x
        } else {
            0
        };
        let off_hash = if dinamico {
            let x = alinhar(cursor, 4);
            cursor = x + hash_bytes.len();
            x
        } else {
            0
        };
        let off_dynsym = if dinamico {
            let x = alinhar(cursor, 8);
            cursor = x + dynsym.len();
            x
        } else {
            0
        };
        let off_dynstr = if dinamico {
            let x = cursor;
            cursor += dynstr.len();
            x
        } else {
            0
        };
        let off_rela = if dinamico {
            let x = alinhar(cursor, 8);
            cursor = x + 24 * n_ext;
            x
        } else {
            0
        };
        let off_rodata = alinhar(cursor, 8);
        cursor = off_rodata + rodata_len;
        let off_text = alinhar(cursor, PAGE_SIZE);
        let off_plt = off_text + text_len;
        let rx_size = text_len + plt_len;
        cursor = off_plt + plt_len;
        let off_rw = alinhar(cursor, PAGE_SIZE);
        let off_got = off_rw;
        let got_size = 8 * n_ext;
        cursor = off_got + got_size;
        let off_data = alinhar(cursor, 8);
        cursor = off_data + data_len;
        let dynamic_size = if dinamico { 16 * 11 } else { 0 };
        let off_dynamic = if dinamico {
            let x = alinhar(cursor, 8);
            cursor = x + dynamic_size;
            x
        } else {
            0
        };
        let off_bss = cursor;
        let rw_filesz = cursor - off_rw;
        let rw_memsz = rw_filesz + bss_size;

        // ----- Nomes e índices das seções -----
        let mut nomes: Vec<&'static str> = vec![""];
        if dinamico {
            nomes.extend_from_slice(&[".interp", ".hash", ".dynsym", ".dynstr", ".rela.dyn"]);
        }
        nomes.extend_from_slice(&[".rodata", ".text"]);
        if dinamico {
            nomes.extend_from_slice(&[".plt", ".got"]);
        }
        nomes.push(".data");
        if dinamico {
            nomes.push(".dynamic");
        }
        nomes.extend_from_slice(&[".bss", ".symtab", ".strtab", ".shstrtab"]);
        let n_sec = nomes.len();
        let indice_secao = |nome: &str| -> u32 {
            nomes
                .iter()
                .position(|n| *n == nome)
                .unwrap_or_else(|| panic!("seção ausente: {}", nome)) as u32
        };

        let va = |off: usize| -> u64 { BASE_VA + off as u64 };
        let va_rodata = va(off_rodata);
        let va_text = va(off_text);
        let va_plt = va(off_plt);
        let va_got = va(off_got);
        let va_hash = va(off_hash);
        let va_dynsym = va(off_dynsym);
        let va_dynstr = va(off_dynstr);
        let va_rela = va(off_rela);
        let va_dynamic = va(off_dynamic);

        // ----- Conteúdo do .rela.dyn e .dynamic (dependentes de VA) -----
        let mut rela_bytes = Vec::new();
        if dinamico {
            for i in 0..n_ext {
                let r_offset = va_got + (i * 8) as u64;
                let r_info = (((i + 1) as u64) << 32) | 6u64; // R_X86_64_GLOB_DAT
                rela_bytes.extend_from_slice(&r_offset.to_le_bytes());
                rela_bytes.extend_from_slice(&r_info.to_le_bytes());
                rela_bytes.extend_from_slice(&0u64.to_le_bytes());
            }
        }

        let mut dynamic_bytes = Vec::new();
        if dinamico {
            let entradas: [(u64, u64); 11] = [
                (1, libc_nome_off as u64),            // DT_NEEDED
                (4, va_hash),                         // DT_HASH
                (5, va_dynstr),                       // DT_STRTAB
                (6, va_dynsym),                       // DT_SYMTAB
                (10, dynstr.len() as u64),            // DT_STRSZ
                (11, 24),                             // DT_SYMENT
                (7, va_rela),                         // DT_RELA
                (8, rela_bytes.len() as u64),         // DT_RELASZ
                (9, 24),                              // DT_RELAENT
                (3, va_got),                          // DT_PLTGOT
                (0, 0),                               // DT_NULL
            ];
            for (tag, valor) in entradas {
                dynamic_bytes.extend_from_slice(&tag.to_le_bytes());
                dynamic_bytes.extend_from_slice(&valor.to_le_bytes());
            }
        }

        // ----- Tabela de símbolos e strings (não carregadas) -----
        let text_idx = indice_secao(".text") as u16;
        let (symtab_bytes, strtab_bytes, symtab_info) = self.construir_symtab(va_text, text_idx)?;

        let off_symtab = alinhar(cursor, 8);
        let off_strtab = off_symtab + symtab_bytes.len();
        let off_shstrtab = off_strtab + strtab_bytes.len();

        // Conteúdo de .shstrtab
        let mut shstrtab = vec![0u8];
        let mut nome_secao_offsets: Vec<u32> = Vec::with_capacity(n_sec);
        for nome in &nomes {
            if nome.is_empty() {
                nome_secao_offsets.push(0);
            } else {
                let off = shstrtab.len() as u32;
                shstrtab.extend_from_slice(nome.as_bytes());
                shstrtab.push(0);
                nome_secao_offsets.push(off);
            }
        }
        let off_shdr = alinhar(off_shstrtab + shstrtab.len(), 8);
        let tamanho_total = off_shdr + 64 * n_sec;

        // ----- Seções -----
        let mut secoes: Vec<SecaoElf> = Vec::with_capacity(n_sec);
        secoes.push(SecaoElf::nula());
        if dinamico {
            secoes.push(SecaoElf::nova(
                SHT_PROGBITS, SHF_ALLOC, va(off_interp), off_interp, interp.len(), 0, 0, 1, 0, None,
            ));
            secoes.push(SecaoElf::nova(
                SHT_HASH, SHF_ALLOC, va_hash, off_hash, hash_bytes.len(), 0, 0, 4, 4,
                Some(".dynsym"),
            ));
            secoes.push(SecaoElf::nova(
                SHT_DYNSYM,
                SHF_ALLOC,
                va_dynsym,
                off_dynsym,
                dynsym.len(),
                1, // sh_info: primeiro símbolo global (após o nulo local)
                0,
                8,
                24,
                Some(".dynstr"),
            ));
            secoes.push(SecaoElf::nova(
                SHT_STRTAB, SHF_ALLOC, va_dynstr, off_dynstr, dynstr.len(), 0, 0, 1, 0, None,
            ));
            secoes.push(SecaoElf::nova(
                SHT_RELA, SHF_ALLOC, va_rela, off_rela, rela_bytes.len(), 0, 0, 8, 24,
                Some(".dynsym"),
            ));
        }
        secoes.push(SecaoElf::nova(
            SHT_PROGBITS, SHF_ALLOC, va_rodata, off_rodata, rodata_len, 0, 0, 8, 0, None,
        ));
        secoes.push(SecaoElf::nova(
            SHT_PROGBITS,
            SHF_ALLOC | SHF_EXECINSTR,
            va_text,
            off_text,
            text_len,
            0,
            0,
            16,
            0,
            None,
        ));
        if dinamico {
            secoes.push(SecaoElf::nova(
                SHT_PROGBITS,
                SHF_ALLOC | SHF_EXECINSTR,
                va_plt,
                off_plt,
                plt_len,
                0,
                0,
                16,
                0,
                None,
            ));
            secoes.push(SecaoElf::nova(
                SHT_PROGBITS, SHF_ALLOC | SHF_WRITE, va_got, off_got, got_size, 0, 0, 8, 0, None,
            ));
        }
        secoes.push(SecaoElf::nova(
            SHT_PROGBITS, SHF_ALLOC | SHF_WRITE, va(off_data), off_data, data_len, 0, 0, 8, 0, None,
        ));
        if dinamico {
            secoes.push(SecaoElf::nova(
                SHT_DYNAMIC,
                SHF_ALLOC | SHF_WRITE,
                va_dynamic,
                off_dynamic,
                dynamic_bytes.len(),
                0,
                0,
                8,
                16,
                Some(".dynstr"),
            ));
        }
        secoes.push(SecaoElf::nova(
            SHT_NOBITS,
            SHF_ALLOC | SHF_WRITE,
            va(off_bss),
            off_bss,
            bss_size,
            0,
            0,
            8,
            0,
            None,
        ));
        secoes.push(SecaoElf::nova(
            SHT_SYMTAB,
            0,
            0,
            off_symtab,
            symtab_bytes.len(),
            symtab_info,
            0,
            8,
            24,
            Some(".strtab"),
        ));
        secoes.push(SecaoElf::nova(
            SHT_STRTAB, 0, 0, off_strtab, strtab_bytes.len(), 0, 0, 1, 0, None,
        ));
        secoes.push(SecaoElf::nova(
            SHT_STRTAB, 0, 0, off_shstrtab, shstrtab.len(), 0, 0, 1, 0, None,
        ));
        if secoes.len() != n_sec {
            return Err(format!(
                "erro interno ELF: {} seções descritas, {} esperadas",
                secoes.len(),
                n_sec
            ));
        }
        let link_por_nome: HashMap<&str, u32> = nomes
            .iter()
            .enumerate()
            .map(|(i, n)| (*n, i as u32))
            .collect();
        for sec in secoes.iter_mut() {
            if let Some(nome_link) = sec.link_nome {
                sec.link = *link_por_nome
                    .get(nome_link)
                    .ok_or_else(|| format!("seção de link '{}' ausente", nome_link))?;
            }
        }

        // ----- Resolve fixups do texto -----
        let mut texto = self.emissor.bytes.clone();
        for fixup in &self.emissor.fixups {
            match fixup {
                Fixup::Rel32 { pos, alvo } => {
                    let alvo_off = if let Some(off) = self.emissor.rotulos.get(alvo) {
                        *off as i64
                    } else if let Some(off) = self.rotulos_plt.get(alvo) {
                        (text_len + *off) as i64
                    } else {
                        return Err(format!("referência a rótulo não definido: '{}'", alvo));
                    };
                    let rel = alvo_off - (*pos as i64 + 4);
                    if rel < i32::MIN as i64 || rel > i32::MAX as i64 {
                        return Err(format!("salto relativo fora do alcance para '{}'", alvo));
                    }
                    if *pos + 4 > texto.len() {
                        return Err("fixup de salto fora do código".to_string());
                    }
                    texto[*pos..*pos + 4].copy_from_slice(&(rel as i32).to_le_bytes());
                }
                Fixup::StringImm { pos, offset } => {
                    if *pos + 8 > texto.len() {
                        return Err("fixup de string fora do código".to_string());
                    }
                    let endereco = va_rodata + *offset as u64;
                    texto[*pos..*pos + 8].copy_from_slice(&endereco.to_le_bytes());
                }
            }
        }

        // ----- Stubs PLT: jmp qword ptr [rip + disp32] -> slot do GOT -----
        let mut plt_bytes = self.plt.clone();
        if dinamico {
            for i in 0..n_ext {
                let got_slot = va_got + (i * 8) as u64;
                let proxima_instrucao = va_plt + (i * 16) as u64 + 6;
                let disp = got_slot as i64 - proxima_instrucao as i64;
                if disp < i32::MIN as i64 || disp > i32::MAX as i64 {
                    return Err("stub PLT fora do alcance de disp32".to_string());
                }
                let base = i * 16 + 2;
                if base + 4 > plt_bytes.len() {
                    return Err("stub PLT inválido".to_string());
                }
                plt_bytes[base..base + 4].copy_from_slice(&(disp as i32).to_le_bytes());
            }
        }

        // ----- Cabeçalho ELF e program headers -----
        let entry = self
            .emissor
            .posicao_rotulo("_start")
            .map(|off| va_text + off as u64)
            .ok_or_else(|| "ponto de entrada _start ausente".to_string())?;

        let mut hdr = Vec::with_capacity(64);
        hdr.extend_from_slice(b"\x7fELF");
        hdr.extend_from_slice(&[2, 1, 1, 0]);
        hdr.extend_from_slice(&[0u8; 8]);
        hdr.extend_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        hdr.extend_from_slice(&62u16.to_le_bytes()); // EM_X86_64
        hdr.extend_from_slice(&1u32.to_le_bytes()); // EV_CURRENT
        hdr.extend_from_slice(&entry.to_le_bytes());
        hdr.extend_from_slice(&64u64.to_le_bytes()); // e_phoff
        hdr.extend_from_slice(&(off_shdr as u64).to_le_bytes()); // e_shoff
        hdr.extend_from_slice(&0u32.to_le_bytes()); // e_flags
        hdr.extend_from_slice(&64u16.to_le_bytes());
        hdr.extend_from_slice(&56u16.to_le_bytes());
        hdr.extend_from_slice(&(n_phdr as u16).to_le_bytes());
        hdr.extend_from_slice(&64u16.to_le_bytes());
        hdr.extend_from_slice(&(n_sec as u16).to_le_bytes());
        hdr.extend_from_slice(&(indice_secao(".shstrtab") as u16).to_le_bytes());
        if hdr.len() != 64 {
            return Err("erro interno: cabeçalho ELF com tamanho inválido".to_string());
        }

        let mut phdrs = Vec::with_capacity(n_phdr * 56);
        let adicionar_phdr = |dst: &mut Vec<u8>,
                              tipo: u32,
                              flags: u32,
                              offset: usize,
                              vaddr: u64,
                              filesz: usize,
                              memsz: usize,
                              align: u64| {
            dst.extend_from_slice(&tipo.to_le_bytes());
            dst.extend_from_slice(&flags.to_le_bytes());
            dst.extend_from_slice(&(offset as u64).to_le_bytes());
            dst.extend_from_slice(&vaddr.to_le_bytes());
            dst.extend_from_slice(&vaddr.to_le_bytes()); // p_paddr
            dst.extend_from_slice(&(filesz as u64).to_le_bytes());
            dst.extend_from_slice(&(memsz as u64).to_le_bytes());
            dst.extend_from_slice(&align.to_le_bytes());
        };

        if dinamico {
            adicionar_phdr(
                &mut phdrs,
                PT_INTERP,
                PF_R,
                off_interp,
                va(off_interp),
                interp.len(),
                interp.len(),
                1,
            );
        }
        // Segmento R: cabeçalho, metadados e .rodata (offset 0 até .text).
        adicionar_phdr(&mut phdrs, PT_LOAD, PF_R, 0, BASE_VA, off_text, off_text, PAGE_SIZE as u64);
        // Segmento RX: .text + .plt.
        adicionar_phdr(
            &mut phdrs,
            PT_LOAD,
            PF_R | PF_X,
            off_text,
            va_text,
            rx_size,
            rx_size,
            PAGE_SIZE as u64,
        );
        // Segmento RW: .got + .data + .dynamic (+ .bss em memória).
        adicionar_phdr(
            &mut phdrs,
            PT_LOAD,
            PF_R | PF_W,
            off_rw,
            va(off_rw),
            rw_filesz,
            rw_memsz,
            PAGE_SIZE as u64,
        );
        if dinamico {
            adicionar_phdr(
                &mut phdrs,
                PT_DYNAMIC,
                PF_R | PF_W,
                off_dynamic,
                va_dynamic,
                dynamic_bytes.len(),
                dynamic_bytes.len(),
                8,
            );
        }
        adicionar_phdr(&mut phdrs, PT_GNU_STACK, PF_R | PF_W, 0, 0, 0, 0, 0x10);

        // ----- Monta o arquivo -----
        let mut saida = vec![0u8; tamanho_total];
        escrever_em(&mut saida, 0, &hdr);
        escrever_em(&mut saida, 64, &phdrs);
        if dinamico {
            escrever_em(&mut saida, off_interp, &interp);
            escrever_em(&mut saida, off_hash, &hash_bytes);
            escrever_em(&mut saida, off_dynsym, &dynsym);
            escrever_em(&mut saida, off_dynstr, &dynstr);
            escrever_em(&mut saida, off_rela, &rela_bytes);
            escrever_em(&mut saida, off_dynamic, &dynamic_bytes);
        }
        escrever_em(&mut saida, off_rodata, &self.rodata);
        escrever_em(&mut saida, off_text, &texto);
        if dinamico {
            escrever_em(&mut saida, off_plt, &plt_bytes);
            // .got começa zerado; o carregador dinâmico preenche via .rela.dyn.
        }
        if !self.dados.is_empty() {
            escrever_em(&mut saida, off_data, &self.dados);
        }
        escrever_em(&mut saida, off_symtab, &symtab_bytes);
        escrever_em(&mut saida, off_strtab, &strtab_bytes);
        escrever_em(&mut saida, off_shstrtab, &shstrtab);

        // Cabeçalhos de seção.
        for (i, sec) in secoes.iter().enumerate() {
            let mut sh = Vec::with_capacity(64);
            sh.extend_from_slice(&nome_secao_offsets[i].to_le_bytes());
            sh.extend_from_slice(&sec.tipo.to_le_bytes());
            sh.extend_from_slice(&sec.flags.to_le_bytes());
            sh.extend_from_slice(&sec.addr.to_le_bytes());
            sh.extend_from_slice(&(sec.offset as u64).to_le_bytes());
            sh.extend_from_slice(&(sec.size as u64).to_le_bytes());
            sh.extend_from_slice(&sec.link.to_le_bytes());
            sh.extend_from_slice(&sec.info.to_le_bytes());
            sh.extend_from_slice(&sec.addralign.to_le_bytes());
            sh.extend_from_slice(&sec.entsize.to_le_bytes());
            if sh.len() != 64 {
                return Err("erro interno: section header inválido".to_string());
            }
            escrever_em(&mut saida, off_shdr + i * 64, &sh);
        }

        Ok(saida)
    }

    /// Escreve o ELF64 gerado em `caminho` com permissão de execução (0755).
    pub fn gravar_elf64(&self, caminho: &str, entrada: &str) -> Result<(), String> {
        let binario = self.para_elf64(entrada)?;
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
}

// --------- Constantes e utilitários ELF64 ---------

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
const PT_GNU_STACK: u32 = 0x6474_E551;

const PF_X: u32 = 1;
const PF_W: u32 = 2;
const PF_R: u32 = 4;

const SHT_PROGBITS: u32 = 1;
const SHT_SYMTAB: u32 = 2;
const SHT_STRTAB: u32 = 3;
const SHT_RELA: u32 = 4;
const SHT_HASH: u32 = 5;
const SHT_DYNAMIC: u32 = 6;
const SHT_NOBITS: u32 = 8;
const SHT_DYNSYM: u32 = 11;

const SHF_WRITE: u64 = 1;
const SHF_ALLOC: u64 = 2;
const SHF_EXECINSTR: u64 = 4;

struct SecaoElf {
    tipo: u32,
    flags: u64,
    addr: u64,
    offset: usize,
    size: usize,
    link: u32,
    link_nome: Option<&'static str>,
    info: u32,
    addralign: u64,
    entsize: u64,
}

impl SecaoElf {
    fn nula() -> Self {
        Self {
            tipo: 0,
            flags: 0,
            addr: 0,
            offset: 0,
            size: 0,
            link: 0,
            link_nome: None,
            info: 0,
            addralign: 0,
            entsize: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn nova(
        tipo: u32,
        flags: u64,
        addr: u64,
        offset: usize,
        size: usize,
        info: u32,
        _reservado: u32,
        addralign: u64,
        entsize: u64,
        link_nome: Option<&'static str>,
    ) -> Self {
        Self {
            tipo,
            flags,
            addr,
            offset,
            size,
            link: 0,
            link_nome,
            info,
            addralign,
            entsize,
        }
    }
}

fn adicionar_nome_strtab(strtab: &mut Vec<u8>, nome: &str) -> u32 {
    let off = strtab.len() as u32;
    strtab.extend_from_slice(nome.as_bytes());
    strtab.push(0);
    off
}

fn escrever_simbolo(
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

fn escrever_em(dst: &mut [u8], offset: usize, data: &[u8]) {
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
