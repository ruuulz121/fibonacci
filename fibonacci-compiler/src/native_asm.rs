//! Mini-montador x86_64 usado pelo gerador nativo da fibonacci.
//!
//! Codifica instruções diretamente em bytes, sem dependências externas.
//! Cobre apenas o subconjunto necessário ao gerador (System V AMD64, SSE2
//! escalar, saltos relativos e imediatos de 64 bits com relocação adiada).

use std::collections::HashMap;

/// Registrador de propósito geral x86_64 (numeração oficial da arquitetura).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Reg {
    Rax = 0,
    Rcx = 1,
    Rdx = 2,
    Rbx = 3,
    Rsp = 4,
    Rbp = 5,
    Rsi = 6,
    Rdi = 7,
    R8 = 8,
    R9 = 9,
    R10 = 10,
    R11 = 11,
    R12 = 12,
    R13 = 13,
    R14 = 14,
    R15 = 15,
}

impl Reg {
    #[inline]
    pub fn cod(self) -> u8 {
        self as u8
    }
    #[inline]
    pub fn estendido(self) -> bool {
        (self as u8) >= 8
    }
}

/// Condições de salto (`jcc` / `setcc`): valores 0x0..0xF da arquitetura.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cond {
    O = 0x0,
    No = 0x1,
    B = 0x2,
    Ae = 0x3,
    E = 0x4,
    Ne = 0x5,
    Be = 0x6,
    A = 0x7,
    S = 0x8,
    Ns = 0x9,
    P = 0xA,
    Np = 0xB,
    L = 0xC,
    Ge = 0xD,
    Le = 0xE,
    G = 0xF,
}

/// Correções adiadas até o layout final do ELF.
#[derive(Debug, Clone)]
pub enum Fixup {
    /// Deslocamento rel32 em `pos` (já apontando para os 4 bytes) para um rótulo.
    Rel32 { pos: usize, alvo: String },
    /// Imediato de 64 bits em `pos` que deve receber `va_rodata + offset`.
    StringImm { pos: usize, offset: usize },
    /// Imediato de 64 bits em `pos` que deve receber o endereço virtual de um
    /// global no BSS (`base_bss + offset`).
    BssImm { pos: usize, offset: usize },
    /// Imediato de 64 bits em `pos` que deve receber o endereço virtual
    /// absoluto de um rótulo de código.
    CodeImm { pos: usize, alvo: String },
}

/// Emissor de código com rótulos simbólicos e fixups.
pub struct Emissor {
    pub bytes: Vec<u8>,
    pub rotulos: HashMap<String, usize>,
    pub fixups: Vec<Fixup>,
    contador: usize,
}

impl Emissor {
    pub fn novo() -> Self {
        Self {
            bytes: Vec::new(),
            rotulos: HashMap::new(),
            fixups: Vec::new(),
            contador: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn byte(&mut self, b: u8) {
        self.bytes.push(b);
    }

    pub fn bytes(&mut self, bs: &[u8]) {
        self.bytes.extend_from_slice(bs);
    }

    pub fn u32_le(&mut self, v: u32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    pub fn i32_le(&mut self, v: i32) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u64_le(&mut self, v: u64) {
        self.bytes.extend_from_slice(&v.to_le_bytes());
    }

    pub fn rotulo(&mut self, nome: &str) {
        self.rotulos.insert(nome.to_string(), self.bytes.len());
    }

    pub fn rotulo_unico(&mut self, prefixo: &str) -> String {
        let nome = format!(".L{}_{}", prefixo, self.contador);
        self.contador += 1;
        nome
    }

    pub fn posicao_rotulo(&self, nome: &str) -> Option<usize> {
        self.rotulos.get(nome).copied()
    }

    /// Emite o prefixo REX quando necessário. `w` = REX.W, `r/x/b` = extensões.
    fn rex(&mut self, w: bool, r: bool, x: bool, b: bool) {
        if w || r || x || b {
            self.byte(
                0x40 | ((w as u8) << 3) | ((r as u8) << 2) | ((x as u8) << 1) | (b as u8),
            );
        }
    }

    fn modrm_reg(&mut self, reg_field: u8, rm: u8) {
        self.byte(0xC0 | ((reg_field & 7) << 3) | (rm & 7));
    }

    /// ModRM (+ SIB e deslocamento) para operandos de memória `[base + disp]`.
    fn modrm_mem(&mut self, reg_field: u8, base: Reg, disp: i32) {
        let b = base.cod() & 7;
        let precisa_sib = b == 4; // RSP / R12
        let (mod_bits, disp_bytes): (u8, u8) =
            if disp == 0 && b != 5 { (0, 0) } else if (-128..=127).contains(&disp) { (1, 1) } else { (2, 4) };
        let rm = if precisa_sib { 4 } else { b };
        self.byte((mod_bits << 6) | ((reg_field & 7) << 3) | rm);
        if precisa_sib {
            // scale=0, index=none (100), base=100 (RSP)
            self.byte(0x24);
        }
        if disp_bytes == 1 {
            self.byte(disp as i8 as u8);
        } else if disp_bytes == 4 {
            self.i32_le(disp);
        }
    }

    /// ModRM (+ SIB e deslocamento) para `[base + index*escala + disp]`.
    fn modrm_sib(&mut self, reg_field: u8, base: Reg, index: Option<Reg>, escala: u8, disp: i32) {
        let b = base.cod() & 7;
        let (mod_bits, disp_bytes): (u8, u8) =
            if disp == 0 && b != 5 { (0, 0) } else if (-128..=127).contains(&disp) { (1, 1) } else { (2, 4) };
        self.byte((mod_bits << 6) | ((reg_field & 7) << 3) | 4);
        let (idx_bits, scale_bits) = match index {
            Some(idx) => (idx.cod() & 7, escala & 3),
            None => (4, 0),
        };
        self.byte((scale_bits << 6) | (idx_bits << 3) | b);
        if disp_bytes == 1 {
            self.byte(disp as i8 as u8);
        } else if disp_bytes == 4 {
            self.i32_le(disp);
        }
    }

    // --------- Movimentação ---------

    /// `mov dst, src` (64 bits).
    pub fn mov_reg_reg(&mut self, dst: Reg, src: Reg) {
        self.rex(true, src.estendido(), false, dst.estendido());
        self.byte(0x89);
        self.modrm_reg(src.cod(), dst.cod());
    }

    /// `mov reg, imm64` (10 bytes).
    pub fn mov_reg_imm64(&mut self, reg: Reg, valor: u64) {
        self.rex(true, false, false, reg.estendido());
        self.byte(0xB8 + (reg.cod() & 7));
        self.u64_le(valor);
    }

    /// Emite `mov reg, imm64` com imediato zerado e devolve a posição do imediato
    /// para registro de fixup posterior.
    pub fn mov_reg_imm64_placeholder(&mut self, reg: Reg) -> usize {
        self.rex(true, false, false, reg.estendido());
        self.byte(0xB8 + (reg.cod() & 7));
        let pos = self.bytes.len();
        self.u64_le(0);
        pos
    }

    /// `mov reg32, imm32` (zero-estende para 64 bits).
    pub fn mov_reg_imm32(&mut self, reg: Reg, valor: u32) {
        self.rex(false, false, false, reg.estendido());
        self.byte(0xB8 + (reg.cod() & 7));
        self.u32_le(valor);
    }

    /// `mov dst, [base + disp]` (64 bits).
    pub fn mov_reg_mem(&mut self, dst: Reg, base: Reg, disp: i32) {
        self.rex(true, dst.estendido(), false, base.estendido());
        self.byte(0x8B);
        self.modrm_mem(dst.cod(), base, disp);
    }

    /// `mov [base + disp], src` (64 bits).
    pub fn mov_mem_reg(&mut self, base: Reg, disp: i32, src: Reg) {
        self.rex(true, src.estendido(), false, base.estendido());
        self.byte(0x89);
        self.modrm_mem(src.cod(), base, disp);
    }

    /// `lock xchg [base + disp], rax` (64 bits) — swap atômico para
    /// spinlocks: rax recebe o valor antigo (0 = lock adquirido).
    /// Ordem dos prefixes: F0 (legacy) antes do REX, que fica colado ao opcode.
    pub fn lock_xchg_mem64(&mut self, base: Reg, disp: i32) {
        self.byte(0xF0);
        self.rex(true, false, false, base.estendido());
        self.byte(0x87); // XCHG r/m64, r64 (reg = rax)
        self.modrm_mem(0, base, disp);
    }

    /// `mov qword [base + disp], imm32` (imediato com sinal estendido).
    pub fn mov_mem_imm32(&mut self, base: Reg, disp: i32, imm: i32) {
        self.rex(true, false, false, base.estendido());
        self.byte(0xC7);
        self.modrm_mem(0, base, disp); // /0 = MOV
        self.u32_le(imm as u32);
    }

    /// `lock cmpxchg [base + disp], src` (64 bits): compara rax com
    /// [mem]; se igual, [mem] = src (ZF=1); senão rax = [mem] (ZF=0).
    /// Base do bump allocator atômico (isolates concorrentes).
    pub fn lock_cmpxchg_mem64(&mut self, base: Reg, disp: i32, src: Reg) {
        self.byte(0xF0);
        self.rex(true, src.estendido(), false, base.estendido());
        self.byte(0x0F);
        self.byte(0xB1); // CMPXCHG r/m64, r64
        self.modrm_mem(src.cod(), base, disp);
    }

    /// `pause` — hint de spinlock (evita penalidade de memory-order
    /// violation em hyper-threading durante seção crítica curta).
    pub fn pause(&mut self) {
        self.bytes(&[0xF3, 0x90]);
    }

    /// `lock inc qword [base + disp]`.
    pub fn lock_incq_mem64(&mut self, base: Reg, disp: i32) {
        self.byte(0xF0);
        self.rex(true, false, false, base.estendido());
        self.byte(0xFF);
        self.modrm_mem(0, base, disp); // /0 = INC
    }

    /// `lock dec qword [base + disp]`.
    pub fn lock_decq_mem64(&mut self, base: Reg, disp: i32) {
        self.byte(0xF0);
        self.rex(true, false, false, base.estendido());
        self.byte(0xFF);
        self.modrm_mem(1, base, disp); // /1 = DEC
    }

    /// `movzx dst32, byte [base + disp]` (zero-estende para 64 bits).
    pub fn movzx8_reg_mem(&mut self, dst: Reg, base: Reg, disp: i32) {
        self.rex(false, dst.estendido(), false, base.estendido());
        self.bytes(&[0x0F, 0xB6]);
        self.modrm_mem(dst.cod(), base, disp);
    }

    /// `movzx dst32, byte [base + index]`.
    pub fn movzx8_reg_sib(&mut self, dst: Reg, base: Reg, index: Reg) {
        self.rex(false, dst.estendido(), index.estendido(), base.estendido());
        self.bytes(&[0x0F, 0xB6]);
        self.modrm_sib(dst.cod(), base, Some(index), 0, 0);
    }

    /// `cmp byte [base + index], imm8`.
    pub fn cmp_mem8_sib_imm8(&mut self, base: Reg, index: Reg, imm: u8) {
        self.rex(false, false, index.estendido(), base.estendido());
        self.byte(0x80);
        self.modrm_sib(7, base, Some(index), 0, 0);
        self.byte(imm);
    }

    /// `mov byte [base + disp], src8` (src de 8 bits; emite REX se necessário).
    pub fn mov_mem8_reg(&mut self, base: Reg, disp: i32, src: Reg) {
        // Opcode 88 /r: ModRM.reg = origem, r/m = destino.
        if src.cod() >= 4 || base.estendido() {
            self.rex(false, src.estendido(), false, base.estendido());
        }
        self.byte(0x88);
        self.modrm_mem(src.cod(), base, disp);
    }

    /// `mov byte [base + disp], imm8`.
    pub fn mov_mem8_imm(&mut self, base: Reg, disp: i32, imm: u8) {
        self.rex(false, false, false, base.estendido());
        self.byte(0xC6);
        self.modrm_mem(0, base, disp);
        self.byte(imm);
    }

    /// `mov byte [base], src8` usando SIB quando base é RSP.
    pub fn mov_mem8_reg_simples(&mut self, base: Reg, src: Reg) {
        self.mov_mem8_reg(base, 0, src);
    }

    /// `lea dst, [base + disp]`.
    pub fn lea(&mut self, dst: Reg, base: Reg, disp: i32) {
        self.rex(true, dst.estendido(), false, base.estendido());
        self.byte(0x8D);
        self.modrm_mem(dst.cod(), base, disp);
    }

    // --------- Aritmética inteira ---------

    fn alu_reg_reg(&mut self, opcode: u8, dst: Reg, src: Reg) {
        self.rex(true, src.estendido(), false, dst.estendido());
        self.byte(opcode);
        self.modrm_reg(src.cod(), dst.cod());
    }

    pub fn add_reg_reg(&mut self, dst: Reg, src: Reg) {
        self.alu_reg_reg(0x01, dst, src);
    }
    pub fn sub_reg_reg(&mut self, dst: Reg, src: Reg) {
        self.alu_reg_reg(0x29, dst, src);
    }
    pub fn and_reg_reg(&mut self, dst: Reg, src: Reg) {
        self.alu_reg_reg(0x21, dst, src);
    }
    pub fn or_reg_reg(&mut self, dst: Reg, src: Reg) {
        self.alu_reg_reg(0x09, dst, src);
    }
    pub fn xor_reg_reg(&mut self, dst: Reg, src: Reg) {
        self.alu_reg_reg(0x31, dst, src);
    }
    /// `cmp a, b` (flags de `a - b`).
    pub fn cmp_reg_reg(&mut self, a: Reg, b: Reg) {
        self.alu_reg_reg(0x39, a, b);
    }
    /// `test a, b` (flags de `a & b`).
    pub fn test_reg_reg(&mut self, a: Reg, b: Reg) {
        self.alu_reg_reg(0x85, a, b);
    }

    fn alu_reg_imm32(&mut self, extensao: u8, dst: Reg, imm: i32) {
        self.rex(true, false, false, dst.estendido());
        self.byte(0x81);
        self.modrm_reg(extensao, dst.cod());
        self.i32_le(imm);
    }

    pub fn add_reg_imm32(&mut self, dst: Reg, imm: i32) {
        self.alu_reg_imm32(0, dst, imm);
    }
    pub fn sub_reg_imm32(&mut self, dst: Reg, imm: i32) {
        self.alu_reg_imm32(5, dst, imm);
    }
    pub fn cmp_reg_imm32(&mut self, dst: Reg, imm: i32) {
        self.alu_reg_imm32(7, dst, imm);
        // (ordem: 81 /7 id)
    }
    pub fn and_reg_imm32(&mut self, dst: Reg, imm: i32) {
        self.alu_reg_imm32(4, dst, imm);
    }
    pub fn or_reg_imm32(&mut self, dst: Reg, imm: i32) {
        self.alu_reg_imm32(1, dst, imm);
    }

    pub fn imul_reg_reg(&mut self, dst: Reg, src: Reg) {
        self.rex(true, dst.estendido(), false, src.estendido());
        self.bytes(&[0x0F, 0xAF]);
        self.modrm_reg(dst.cod(), src.cod());
    }

    fn grupo_f7(&mut self, extensao: u8, reg: Reg) {
        self.rex(true, false, false, reg.estendido());
        self.byte(0xF7);
        self.modrm_reg(extensao, reg.cod());
    }

    pub fn neg_reg(&mut self, reg: Reg) {
        self.grupo_f7(3, reg);
    }
    pub fn div_reg(&mut self, reg: Reg) {
        self.grupo_f7(6, reg);
    }
    pub fn idiv_reg(&mut self, reg: Reg) {
        self.grupo_f7(7, reg);
    }

    pub fn cqo(&mut self) {
        self.bytes(&[0x48, 0x99]);
    }

    fn grupo_ff(&mut self, extensao: u8, reg: Reg) {
        // REX.W para incrementar/decrementar o registrador completo de 64 bits.
        self.rex(true, false, false, reg.estendido());
        self.byte(0xFF);
        self.modrm_reg(extensao, reg.cod());
    }

    pub fn inc_reg(&mut self, reg: Reg) {
        self.grupo_ff(0, reg);
    }
    pub fn dec_reg(&mut self, reg: Reg) {
        self.grupo_ff(1, reg);
    }

    /// `movsxd dst, src32` (estende 32 -> 64 bits com sinal).
    pub fn movsxd(&mut self, dst: Reg, src: Reg) {
        self.rex(true, dst.estendido(), false, src.estendido());
        self.byte(0x63);
        self.modrm_reg(dst.cod(), src.cod());
    }

    /// `movsx dst64, src8` (estende 8 -> 64 bits com sinal).
    pub fn movsx8(&mut self, dst: Reg, src: Reg) {
        self.rex(true, dst.estendido(), false, src.estendido());
        self.bytes(&[0x0F, 0xBE]);
        self.modrm_reg(dst.cod(), src.cod());
    }

    /// `movsx dst64, src16` (estende 16 -> 64 bits com sinal).
    pub fn movsx16(&mut self, dst: Reg, src: Reg) {
        self.rex(true, dst.estendido(), false, src.estendido());
        self.bytes(&[0x0F, 0xBF]);
        self.modrm_reg(dst.cod(), src.cod());
    }

    /// `movzx dst32, src8` (zero-estende para 64 bits).
    pub fn movzx8(&mut self, dst: Reg, src: Reg) {
        self.rex(false, dst.estendido(), false, src.estendido());
        self.bytes(&[0x0F, 0xB6]);
        self.modrm_reg(dst.cod(), src.cod());
    }

    /// `movzx dst32, src16` (zero-estende para 64 bits).
    pub fn movzx16(&mut self, dst: Reg, src: Reg) {
        self.rex(false, dst.estendido(), false, src.estendido());
        self.bytes(&[0x0F, 0xB7]);
        self.modrm_reg(dst.cod(), src.cod());
    }

    /// `mov dst32, src32` (zera a metade superior de dst).
    pub fn mov32(&mut self, dst: Reg, src: Reg) {
        self.rex(false, dst.estendido(), false, src.estendido());
        self.byte(0x89);
        self.modrm_reg(src.cod(), dst.cod());
    }

    pub fn shr_reg_imm8(&mut self, reg: Reg, imm: u8) {
        self.rex(true, false, false, reg.estendido());
        self.byte(0xC1);
        self.modrm_reg(5, reg.cod());
        self.byte(imm);
    }

    pub fn shl_reg_imm8(&mut self, reg: Reg, imm: u8) {
        self.rex(true, false, false, reg.estendido());
        self.byte(0xC1);
        self.modrm_reg(4, reg.cod());
        self.byte(imm);
    }

    /// `add reg8, imm8` (para dl/al).
    pub fn add_reg8_imm8(&mut self, reg: Reg, imm: u8) {
        if reg.cod() >= 4 {
            self.rex(false, false, false, reg.estendido());
        }
        self.byte(0x80);
        self.modrm_reg(0, reg.cod());
        self.byte(imm);
    }

    /// `and dst8, src8`.
    pub fn and_reg8_reg8(&mut self, dst: Reg, src: Reg) {
        if dst.cod() >= 4 || src.cod() >= 4 {
            self.rex(false, src.estendido(), false, dst.estendido());
        }
        self.byte(0x20);
        self.modrm_reg(src.cod(), dst.cod());
    }

    /// `or dst8, src8`.
    pub fn or_reg8_reg8(&mut self, dst: Reg, src: Reg) {
        if dst.cod() >= 4 || src.cod() >= 4 {
            self.rex(false, src.estendido(), false, dst.estendido());
        }
        self.byte(0x08);
        self.modrm_reg(src.cod(), dst.cod());
    }

    /// `setcc al/dl/cl` (registrador de 8 bits de código 0..3).
    pub fn setcc_reg8(&mut self, rm: Reg, cond: Cond) {
        if rm.cod() >= 4 {
            self.rex(false, false, false, rm.estendido());
        }
        self.bytes(&[0x0F, 0x90 + cond as u8]);
        self.modrm_reg(0, rm.cod());
    }

    pub fn movzx_eax_al(&mut self) {
        self.bytes(&[0x0F, 0xB6, 0xC0]);
    }

    // --------- Pilha / controle ---------

    pub fn push(&mut self, reg: Reg) {
        if reg.estendido() {
            self.byte(0x41);
        }
        self.byte(0x50 + (reg.cod() & 7));
    }

    pub fn pop(&mut self, reg: Reg) {
        if reg.estendido() {
            self.byte(0x41);
        }
        self.byte(0x58 + (reg.cod() & 7));
    }

    pub fn ret(&mut self) {
        self.byte(0xC3);
    }

    pub fn leave(&mut self) {
        self.byte(0xC9);
    }

    pub fn nop(&mut self) {
        self.byte(0x90);
    }

    pub fn syscall(&mut self) {
        self.bytes(&[0x0F, 0x05]);
    }

    pub fn call_reg(&mut self, reg: Reg) {
        self.rex(false, false, false, reg.estendido());
        self.byte(0xFF);
        self.modrm_reg(2, reg.cod());
    }

    /// `call [base + disp]` (chamada indireta pela memória — usada pelos
    /// stubs de isolate para invocar o corpo via `ctx+8`).
    pub fn call_mem(&mut self, base: Reg, disp: i32) {
        self.rex(false, false, false, base.estendido());
        self.byte(0xFF);
        self.modrm_mem(2, base, disp); // /2 = CALL
    }

    pub fn jmp_reg(&mut self, reg: Reg) {
        self.rex(false, false, false, reg.estendido());
        self.byte(0xFF);
        self.modrm_reg(4, reg.cod());
    }

    pub fn call_alvo(&mut self, alvo: &str) {
        self.byte(0xE8);
        let pos = self.bytes.len();
        self.u32_le(0);
        self.fixups.push(Fixup::Rel32 { pos, alvo: alvo.to_string() });
    }

    pub fn jmp_alvo(&mut self, alvo: &str) {
        self.byte(0xE9);
        let pos = self.bytes.len();
        self.u32_le(0);
        self.fixups.push(Fixup::Rel32 { pos, alvo: alvo.to_string() });
    }

    pub fn jcc_alvo(&mut self, cond: Cond, alvo: &str) {
        self.bytes(&[0x0F, 0x80 + cond as u8]);
        let pos = self.bytes.len();
        self.u32_le(0);
        self.fixups.push(Fixup::Rel32 { pos, alvo: alvo.to_string() });
    }

    // --------- SSE2 escalar ---------

    fn rex_sse(&mut self, w: bool, reg_xmm: u8, rm_xmm: u8) {
        self.rex(w, reg_xmm >= 8, false, rm_xmm >= 8);
    }

    /// `movq xmm, reg` (bits do GPR para o XMM).
    /// Prefixo legado 0x66 deve preceder o REX.
    pub fn movq_xmm_reg(&mut self, xmm: u8, reg: Reg) {
        self.byte(0x66);
        self.rex(true, xmm >= 8, false, reg.estendido());
        self.bytes(&[0x0F, 0x6E]);
        self.modrm_reg(xmm & 7, reg.cod());
    }

    /// `movq reg, xmm` (bits do XMM para o GPR).
    pub fn movq_reg_xmm(&mut self, reg: Reg, xmm: u8) {
        self.byte(0x66);
        self.rex(true, xmm >= 8, false, reg.estendido());
        self.bytes(&[0x0F, 0x7E]);
        self.modrm_reg(xmm & 7, reg.cod());
    }

    fn sse_reg_reg(&mut self, prefixo: u8, opcode: u8, dst: u8, src: u8) {
        if prefixo != 0 {
            self.byte(prefixo);
        }
        self.rex(false, dst >= 8, false, src >= 8);
        self.bytes(&[0x0F, opcode]);
        self.modrm_reg(dst & 7, src & 7);
    }

    pub fn movsd_xmm_xmm(&mut self, dst: u8, src: u8) {
        self.sse_reg_reg(0xF2, 0x10, dst, src);
    }
    pub fn addsd(&mut self, dst: u8, src: u8) {
        self.sse_reg_reg(0xF2, 0x58, dst, src);
    }
    pub fn subsd(&mut self, dst: u8, src: u8) {
        self.sse_reg_reg(0xF2, 0x5C, dst, src);
    }
    pub fn mulsd(&mut self, dst: u8, src: u8) {
        self.sse_reg_reg(0xF2, 0x59, dst, src);
    }
    pub fn divsd(&mut self, dst: u8, src: u8) {
        self.sse_reg_reg(0xF2, 0x5E, dst, src);
    }
    pub fn ucomisd(&mut self, a: u8, b: u8) {
        self.sse_reg_reg(0x66, 0x2E, a, b);
    }
    pub fn xorpd(&mut self, dst: u8, src: u8) {
        self.sse_reg_reg(0x66, 0x57, dst, src);
    }
    /// `cvtsd2ss dst, src` (f64 -> f32).
    pub fn cvtsd2ss(&mut self, dst: u8, src: u8) {
        self.sse_reg_reg(0xF2, 0x5A, dst, src);
    }
    /// `cvtss2sd dst, src` (f32 -> f64).
    pub fn cvtss2sd(&mut self, dst: u8, src: u8) {
        self.sse_reg_reg(0xF3, 0x5A, dst, src);
    }

    pub fn cvtsi2sd(&mut self, xmm: u8, reg: Reg) {
        self.byte(0xF2);
        self.rex(true, xmm >= 8, false, reg.estendido());
        self.bytes(&[0x0F, 0x2A]);
        self.modrm_reg(xmm & 7, reg.cod());
    }

    pub fn cvttsd2si(&mut self, reg: Reg, xmm: u8) {
        self.byte(0xF2);
        self.rex(true, reg.estendido(), false, xmm >= 8);
        self.bytes(&[0x0F, 0x2C]);
        self.modrm_reg(reg.cod(), xmm & 7);
    }

    pub fn movsd_xmm_mem(&mut self, dst: u8, base: Reg, disp: i32) {
        self.byte(0xF2);
        self.rex(false, dst >= 8, false, base.estendido());
        self.bytes(&[0x0F, 0x10]);
        self.modrm_mem(dst & 7, base, disp);
    }

    pub fn movsd_mem_xmm(&mut self, base: Reg, disp: i32, src: u8) {
        self.byte(0xF2);
        self.rex(false, src >= 8, false, base.estendido());
        self.bytes(&[0x0F, 0x11]);
        self.modrm_mem(src & 7, base, disp);
    }

    /// `movq [base + disp], xmm` (66 0F D7 /r — grava os 64 bits baixos;
    /// usado para empacotar argumentos float no contexto do isolate).
    pub fn movq_mem_xmm(&mut self, base: Reg, disp: i32, src: u8) {
        self.byte(0x66);
        self.rex(false, src >= 8, false, base.estendido());
        self.bytes(&[0x0F, 0xD7]);
        self.modrm_mem(src & 7, base, disp);
    }
}

impl Default for Emissor {
    fn default() -> Self {
        Self::novo()
    }
}
