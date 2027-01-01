//! Backends de formato de objeto para o gerador nativo x86_64 (v0.5.4).
//!
//! Cada backend converte o código x86_64 já gerado pelo `NativeCodegen` num
//! binário executável para uma plataforma específica:
//! - `Elf64`  — Linux x86_64 (ELF64, estático ou dinâmico com libc.so.6)
//! - `Macho64`— macOS x86_64 (Mach-O)
//! - `Pe64`   — Windows x86_64 (PE32+)

use crate::native_codegen::{adicionar_nome_strtab, escrever_em, escrever_simbolo, ExternoNativo, NativeCodegen};
use std::collections::HashMap;

/// Formato de objeto suportado pelo compilador nativo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatoObjeto {
    Elf64,
    Macho64,
    Pe64,
}

impl FormatoObjeto {
    pub fn extensao(self) -> &'static str {
        match self {
            FormatoObjeto::Elf64 => "",
            FormatoObjeto::Macho64 => "",
            FormatoObjeto::Pe64 => ".exe",
        }
    }

    pub fn nome(self) -> &'static str {
        match self {
            FormatoObjeto::Elf64 => "ELF64 Linux x86_64",
            FormatoObjeto::Macho64 => "Mach-O macOS x86_64",
            FormatoObjeto::Pe64 => "PE32+ Windows x86_64",
        }
    }
}

/// Assinatura de um backend de formato de objeto.
pub trait Backend {
    fn nome(&self) -> &'static str;
    fn montar(&self, codegen: &NativeCodegen, entrada: &str) -> Result<Vec<u8>, String>;
}

/// Endereço base dos binários gerados (não PIE).
const BASE_VA: u64 = 0x400000;
// No macOS, executáveis não-PIE costumam ser linkados em 0x100000000.
const BASE_MACOS: u64 = 0x1000_0000;
const PAGE_SIZE: usize = 0x1000;

fn alinhar(v: usize, a: usize) -> usize {
    (v + a - 1) & !(a - 1)
}

// ========================================================================
// ELF64 (Linux x86_64)
// ========================================================================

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
            tipo: 0, flags: 0, addr: 0, offset: 0, size: 0,
            link: 0, link_nome: None, info: 0, addralign: 0, entsize: 0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn nova(
        tipo: u32, flags: u64, addr: u64, offset: usize, size: usize,
        info: u32, _reservado: u32, addralign: u64, entsize: u64,
        link_nome: Option<&'static str>,
    ) -> Self {
        Self { tipo, flags, addr, offset, size, link: 0, link_nome, info, addralign, entsize }
    }
}

pub struct Elf64Backend;

impl Backend for Elf64Backend {
    fn nome(&self) -> &'static str { "ELF64 Linux x86_64" }
    fn montar(&self, codegen: &NativeCodegen, entrada: &str) -> Result<Vec<u8>, String> {
        montar_elf64(codegen, entrada)
    }
}

fn montar_elf64(codegen: &NativeCodegen, _entrada: &str) -> Result<Vec<u8>, String> {
    if !codegen.esta_finalizado() {
        return Err("gerador nativo não finalizado: chame compilar_programa/finalizar antes".to_string());
    }

    let n_ext = codegen.externas().len();
    let dinamico = n_ext > 0;
    let n_phdr: usize = if dinamico { 6 } else { 4 };
    let text_len = codegen.codigo_bytes().len();
    let plt_len = codegen.plt_bytes().len();
    let rodata_len = codegen.rodata_bytes().len();
    let data_len = codegen.dados_bytes().len();
    let bss_size = codegen.tamanho_bss() as usize;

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
        for ext in codegen.externas() {
            let off = dynstr.len() as u32;
            dynstr.extend_from_slice(ext.nome.as_bytes());
            dynstr.push(0);
            nomes_dynsym_off.push(off);
        }
    }

    let mut dynsym = Vec::new();
    if dinamico {
        dynsym.extend_from_slice(&[0u8; 24]);
        for off_nome in &nomes_dynsym_off {
            escrever_simbolo(&mut dynsym, *off_nome, 0x12, 0, 0, 0, 0);
        }
    }

    let mut hash_bytes = Vec::new();
    if dinamico {
        hash_bytes.extend_from_slice(&1u32.to_le_bytes());
        hash_bytes.extend_from_slice(&((n_ext + 1) as u32).to_le_bytes());
        hash_bytes.extend_from_slice(&1u32.to_le_bytes());
        hash_bytes.extend_from_slice(&0u32.to_le_bytes());
        for i in 1..=n_ext {
            let prox = if i < n_ext { (i + 1) as u32 } else { 0 };
            hash_bytes.extend_from_slice(&prox.to_le_bytes());
        }
    }

    let mut cursor = 64 + n_phdr * 56;

    let off_interp = if dinamico {
        let x = cursor; cursor += interp.len(); x
    } else { 0 };
    let off_hash = if dinamico {
        let x = alinhar(cursor, 4); cursor = x + hash_bytes.len(); x
    } else { 0 };
    let off_dynsym = if dinamico {
        let x = alinhar(cursor, 8); cursor = x + dynsym.len(); x
    } else { 0 };
    let off_dynstr = if dinamico {
        let x = cursor; cursor += dynstr.len(); x
    } else { 0 };
    let off_rela = if dinamico {
        let x = alinhar(cursor, 8); cursor = x + 24 * n_ext; x
    } else { 0 };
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
        let x = alinhar(cursor, 8); cursor = x + dynamic_size; x
    } else { 0 };
    let off_bss = cursor;
    let rw_filesz = cursor - off_rw;
    let rw_memsz = rw_filesz + bss_size;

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
        nomes.iter().position(|n| *n == nome).unwrap_or_else(|| panic!("seção ausente: {}", nome)) as u32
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

    let mut rela_bytes = Vec::new();
    if dinamico {
        for i in 0..n_ext {
            let r_offset = va_got + (i * 8) as u64;
            let r_info = (((i + 1) as u64) << 32) | 6u64;
            rela_bytes.extend_from_slice(&r_offset.to_le_bytes());
            rela_bytes.extend_from_slice(&r_info.to_le_bytes());
            rela_bytes.extend_from_slice(&0u64.to_le_bytes());
        }
    }

    let mut dynamic_bytes = Vec::new();
    if dinamico {
        let entradas: [(u64, u64); 11] = [
            (1, libc_nome_off as u64), (4, va_hash), (5, va_dynstr), (6, va_dynsym),
            (10, dynstr.len() as u64), (11, 24), (7, va_rela),
            (8, rela_bytes.len() as u64), (9, 24), (3, va_got), (0, 0),
        ];
        for (tag, valor) in entradas {
            dynamic_bytes.extend_from_slice(&tag.to_le_bytes());
            dynamic_bytes.extend_from_slice(&valor.to_le_bytes());
        }
    }

    let text_idx = indice_secao(".text") as u16;
    let (symtab_bytes, strtab_bytes, symtab_info) = construir_symtab_elf(
        codegen, va_text, text_idx,
    )?;

    let off_symtab = alinhar(cursor, 8);
    let off_strtab = off_symtab + symtab_bytes.len();
    let off_shstrtab = off_strtab + strtab_bytes.len();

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

    let mut secoes: Vec<SecaoElf> = Vec::with_capacity(n_sec);
    secoes.push(SecaoElf::nula());
    if dinamico {
        secoes.push(SecaoElf::nova(SHT_PROGBITS, SHF_ALLOC, va(off_interp), off_interp, interp.len(), 0, 0, 1, 0, None));
        secoes.push(SecaoElf::nova(SHT_HASH, SHF_ALLOC, va_hash, off_hash, hash_bytes.len(), 0, 0, 4, 4, Some(".dynsym")));
        secoes.push(SecaoElf::nova(SHT_DYNSYM, SHF_ALLOC, va_dynsym, off_dynsym, dynsym.len(), 1, 0, 8, 24, Some(".dynstr")));
        secoes.push(SecaoElf::nova(SHT_STRTAB, SHF_ALLOC, va_dynstr, off_dynstr, dynstr.len(), 0, 0, 1, 0, None));
        secoes.push(SecaoElf::nova(SHT_RELA, SHF_ALLOC, va_rela, off_rela, rela_bytes.len(), 0, 0, 8, 24, Some(".dynsym")));
    }
    secoes.push(SecaoElf::nova(SHT_PROGBITS, SHF_ALLOC, va_rodata, off_rodata, rodata_len, 0, 0, 8, 0, None));
    secoes.push(SecaoElf::nova(SHT_PROGBITS, SHF_ALLOC | SHF_EXECINSTR, va_text, off_text, text_len, 0, 0, 16, 0, None));
    if dinamico {
        secoes.push(SecaoElf::nova(SHT_PROGBITS, SHF_ALLOC | SHF_EXECINSTR, va_plt, off_plt, plt_len, 0, 0, 16, 0, None));
        secoes.push(SecaoElf::nova(SHT_PROGBITS, SHF_ALLOC | SHF_WRITE, va_got, off_got, got_size, 0, 0, 8, 0, None));
    }
    secoes.push(SecaoElf::nova(SHT_PROGBITS, SHF_ALLOC | SHF_WRITE, va(off_data), off_data, data_len, 0, 0, 8, 0, None));
    if dinamico {
        secoes.push(SecaoElf::nova(SHT_DYNAMIC, SHF_ALLOC | SHF_WRITE, va_dynamic, off_dynamic, dynamic_bytes.len(), 0, 0, 8, 16, Some(".dynstr")));
    }
    secoes.push(SecaoElf::nova(SHT_NOBITS, SHF_ALLOC | SHF_WRITE, va(off_bss), off_bss, bss_size, 0, 0, 8, 0, None));
    secoes.push(SecaoElf::nova(SHT_SYMTAB, 0, 0, off_symtab, symtab_bytes.len(), symtab_info, 0, 8, 24, Some(".strtab")));
    secoes.push(SecaoElf::nova(SHT_STRTAB, 0, 0, off_strtab, strtab_bytes.len(), 0, 0, 1, 0, None));
    secoes.push(SecaoElf::nova(SHT_STRTAB, 0, 0, off_shstrtab, shstrtab.len(), 0, 0, 1, 0, None));

    if secoes.len() != n_sec {
        return Err(format!("erro interno ELF: {} seções descritas, {} esperadas", secoes.len(), n_sec));
    }
    let link_por_nome: HashMap<&str, u32> = nomes.iter().enumerate().map(|(i, n)| (*n, i as u32)).collect();
    for sec in secoes.iter_mut() {
        if let Some(nome_link) = sec.link_nome {
            sec.link = *link_por_nome.get(nome_link).ok_or_else(|| format!("seção de link '{}' ausente", nome_link))?;
        }
    }

    let mut texto = codegen.codigo_bytes().to_vec();
    let plt_off_map = codegen.rotulos_plt();
    for fixup in codegen.codigo_fixups() {
        match fixup {
            crate::native_asm::Fixup::Rel32 { pos, alvo } => {
                let alvo_off = if let Some(off) = codegen.codigo_rotulos().get(alvo) {
                    *off as i64
                } else if let Some(off) = plt_off_map.get(alvo) {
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
            crate::native_asm::Fixup::StringImm { pos, offset } => {
                if *pos + 8 > texto.len() {
                    return Err("fixup de string fora do código".to_string());
                }
                let endereco = va_rodata + *offset as u64;
                texto[*pos..*pos + 8].copy_from_slice(&endereco.to_le_bytes());
            }
            crate::native_asm::Fixup::BssImm { pos, offset } => {
                if *pos + 8 > texto.len() {
                    return Err("fixup de global fora do código".to_string());
                }
                let endereco = va(off_bss) + *offset as u64;
                texto[*pos..*pos + 8].copy_from_slice(&endereco.to_le_bytes());
            }
            crate::native_asm::Fixup::CodeImm { pos, alvo } => {
                if *pos + 8 > texto.len() {
                    return Err("fixup de rótulo fora do código".to_string());
                }
                let off = *codegen.codigo_rotulos().get(alvo)
                    .ok_or_else(|| format!("rótulo '{}' não definido", alvo))?;
                let endereco = va(0) + off as u64;
                texto[*pos..*pos + 8].copy_from_slice(&endereco.to_le_bytes());
            }
        }
    }

    let mut plt_bytes = codegen.plt_bytes().to_vec();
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

    let entry = codegen.codigo_rotulos().get("_start")
        .copied()
        .map(|off| va_text + off as u64)
        .ok_or_else(|| "ponto de entrada _start ausente".to_string())?;

    let mut hdr = Vec::with_capacity(64);
    hdr.extend_from_slice(b"\x7fELF");
    hdr.extend_from_slice(&[2, 1, 1, 0]);
    hdr.extend_from_slice(&[0u8; 8]);
    hdr.extend_from_slice(&2u16.to_le_bytes());
    hdr.extend_from_slice(&62u16.to_le_bytes());
    hdr.extend_from_slice(&1u32.to_le_bytes());
    hdr.extend_from_slice(&entry.to_le_bytes());
    hdr.extend_from_slice(&64u64.to_le_bytes());
    hdr.extend_from_slice(&(off_shdr as u64).to_le_bytes());
    hdr.extend_from_slice(&0u32.to_le_bytes());
    hdr.extend_from_slice(&64u16.to_le_bytes());
    hdr.extend_from_slice(&56u16.to_le_bytes());
    hdr.extend_from_slice(&(n_phdr as u16).to_le_bytes());
    hdr.extend_from_slice(&64u16.to_le_bytes());
    hdr.extend_from_slice(&(n_sec as u16).to_le_bytes());
    hdr.extend_from_slice(&(indice_secao(".shstrtab") as u16).to_le_bytes());

    let mut phdrs = Vec::with_capacity(n_phdr * 56);
    let adicionar_phdr = |dst: &mut Vec<u8>, tipo: u32, flags: u32, offset: usize, vaddr: u64, filesz: usize, memsz: usize, align: u64| {
        dst.extend_from_slice(&tipo.to_le_bytes());
        dst.extend_from_slice(&flags.to_le_bytes());
        dst.extend_from_slice(&(offset as u64).to_le_bytes());
        dst.extend_from_slice(&vaddr.to_le_bytes());
        dst.extend_from_slice(&vaddr.to_le_bytes());
        dst.extend_from_slice(&(filesz as u64).to_le_bytes());
        dst.extend_from_slice(&(memsz as u64).to_le_bytes());
        dst.extend_from_slice(&align.to_le_bytes());
    };

    if dinamico {
        adicionar_phdr(&mut phdrs, PT_INTERP, PF_R, off_interp, va(off_interp), interp.len(), interp.len(), 1);
    }
    adicionar_phdr(&mut phdrs, PT_LOAD, PF_R, 0, BASE_VA, off_text, off_text, PAGE_SIZE as u64);
    adicionar_phdr(&mut phdrs, PT_LOAD, PF_R | PF_X, off_text, va_text, rx_size, rx_size, PAGE_SIZE as u64);
    adicionar_phdr(&mut phdrs, PT_LOAD, PF_R | PF_W, off_rw, va(off_rw), rw_filesz, rw_memsz, PAGE_SIZE as u64);
    if dinamico {
        adicionar_phdr(&mut phdrs, PT_DYNAMIC, PF_R | PF_W, off_dynamic, va_dynamic, dynamic_bytes.len(), dynamic_bytes.len(), 8);
    }
    adicionar_phdr(&mut phdrs, PT_GNU_STACK, PF_R | PF_W, 0, 0, 0, 0, 0x10);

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
    escrever_em(&mut saida, off_rodata, codegen.rodata_bytes());
    escrever_em(&mut saida, off_text, &texto);
    if dinamico {
        escrever_em(&mut saida, off_plt, &plt_bytes);
    }
    if !codegen.dados_bytes().is_empty() {
        escrever_em(&mut saida, off_data, codegen.dados_bytes());
    }
    escrever_em(&mut saida, off_symtab, &symtab_bytes);
    escrever_em(&mut saida, off_strtab, &strtab_bytes);
    escrever_em(&mut saida, off_shstrtab, &shstrtab);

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
        escrever_em(&mut saida, off_shdr + i * 64, &sh);
    }

    Ok(saida)
}

fn construir_symtab_elf(
    codegen: &NativeCodegen,
    va_text: u64,
    text_idx: u16,
) -> Result<(Vec<u8>, Vec<u8>, u32), String> {
    let mut strtab = vec![0u8];
    let mut syms = vec![0u8; 24];

    let mut qtd_locais: u32 = 0;
    for rotina in codegen.rotinas_auxiliares() {
        if let Some(off) = codegen.codigo_rotulos().get(rotina) {
            let nome_off = adicionar_nome_strtab(&mut strtab, rotina);
            escrever_simbolo(&mut syms, nome_off, 0x02, 0, text_idx, va_text + *off as u64, 0);
            qtd_locais += 1;
        }
    }
    let sh_info = 1 + qtd_locais;

    let mut adicionar_funcao_global = |syms: &mut Vec<u8>, strtab: &mut Vec<u8>, nome: &str, off: usize| {
        let nome_off = adicionar_nome_strtab(strtab, nome);
        escrever_simbolo(syms, nome_off, 0x12, 0, text_idx, va_text + off as u64, 0);
    };

    if let Some(off) = codegen.codigo_rotulos().get("_start") {
        adicionar_funcao_global(&mut syms, &mut strtab, "_start", *off);
    } else {
        return Err("rótulo _start não emitido".to_string());
    }
    for funcao in codegen.funcoes_definidas() {
        let off = codegen.codigo_rotulos().get(funcao).ok_or_else(|| format!("rótulo da função '{}' não encontrado", funcao))?;
        adicionar_funcao_global(&mut syms, &mut strtab, funcao, *off);
    }
    for ext in codegen.externas() {
        let nome_off = adicionar_nome_strtab(&mut strtab, &ext.nome);
        escrever_simbolo(&mut syms, nome_off, 0x12, 0, 0, 0, 0);
    }

    Ok((syms, strtab, sh_info))
}

// ========================================================================
// Mach-O (macOS x86_64)
// ========================================================================

pub struct Macho64Backend;

impl Backend for Macho64Backend {
    fn nome(&self) -> &'static str { "Mach-O macOS x86_64" }
    fn montar(&self, codegen: &NativeCodegen, entrada: &str) -> Result<Vec<u8>, String> {
        montar_macho64(codegen, entrada)
    }
}

fn montar_macho64(codegen: &NativeCodegen, _entrada: &str) -> Result<Vec<u8>, String> {
    if !codegen.esta_finalizado() {
        return Err("gerador nativo não finalizado".to_string());
    }

    let mut texto = codegen.codigo_bytes().to_vec();
    let mut plt = codegen.plt_bytes().to_vec();
    let rodata = codegen.rodata_bytes();
    let dados = codegen.dados_bytes();
    let bss_size = codegen.tamanho_bss();
    let externas = codegen.externas();

    const BASE: u64 = 0x1000_0000;

    let text_len = texto.len();
    let plt_len = plt.len();
    let cstring_len = rodata.len();
    let data_len = dados.len();
    let bss_len = bss_size as usize;
    let n_ext = externas.len();
    let la_ptr_len = n_ext * 8;

    // Offsets dentro de __TEXT: código, stubs de chamadas dinâmicas, strings.
    let off_text = 0usize;
    let off_plt = alinhar(text_len, 16);
    let off_cstring = alinhar(off_plt + plt_len, 16);
    let text_total = off_cstring + cstring_len;

    // Offsets dentro de __DATA: dados, bss e ponteiros de símbolos externos.
    let off_data = 0usize;
    let off_bss = alinhar(data_len, 16);
    let off_la_ptr = alinhar(off_bss + bss_len, 16);
    let data_file_size = off_la_ptr + la_ptr_len;
    let data_total = data_file_size;

    // Seções __TEXT e __DATA.
    let nsects_text = if cstring_len > 0 { 2 } else { 1 };
    let mut nsects_data = 0;
    if data_len > 0 { nsects_data += 1; }
    if bss_len > 0 { nsects_data += 1; }
    if n_ext > 0 { nsects_data += 1; }

    // Load commands.
    let cmd_pagezero_size = 72u32; // LC_SEGMENT_64 sem seções
    let cmd_text_size = 72 + nsects_text as u32 * 80;
    let cmd_data_size = 72 + nsects_data as u32 * 80;
    let cmd_linkedit_size = 72u32; // LC_SEGMENT_64 sem seções
    let cmd_main_size = 24u32;     // LC_MAIN
    let cmd_dylinker_size = alinhar(16 + 15, 8) as u32; // "/usr/lib/dyld\0"
    let cmd_dylib_size = alinhar(24 + 25, 8) as u32;    // "/usr/lib/libSystem.B.dylib\0"
    let cmd_st_size = 24u32;       // LC_SYMTAB
    let cmd_dyst_size = 80u32;     // LC_DYSYMTAB
    let cmd_dyld_info_size = 48u32; // LC_DYLD_INFO_ONLY
    let ncmds: u32 = 10;

    let sizeofcmds = cmd_pagezero_size as usize + cmd_text_size as usize
        + cmd_data_size as usize + cmd_linkedit_size as usize + cmd_main_size as usize
        + cmd_dylinker_size as usize + cmd_dylib_size as usize + cmd_st_size as usize
        + cmd_dyst_size as usize + cmd_dyld_info_size as usize;

    // Layout do arquivo: __TEXT começa no offset 0 (cabeçalho + load commands
    // fazem parte da primeira página mapeada), como exige o macOS.
    let hdr_size = 32usize;
    let mut cursor = hdr_size + sizeofcmds;
    let fileoff_text = cursor;
    cursor += text_total;
    let fileoff_data = alinhar(cursor, 4096);
    cursor = fileoff_data + data_file_size;

    // Endereços virtuais.
    let virtext = |off: usize| BASE + fileoff_text as u64 + off as u64;
    let base_data = alinhar(virtext(text_total) as usize, 4096) as u64;
    let data_vmsize = alinhar(data_total, 4096);
    let base_linkedit = base_data + data_vmsize as u64;
    let linkedit_fileoff = alinhar(cursor, 4096);

    // Aplica os fixups de saltos/chamadas e de ponteiros de string.
    let plt_off_map = codegen.rotulos_plt();
    for fixup in codegen.codigo_fixups() {
        match fixup {
            crate::native_asm::Fixup::Rel32 { pos, alvo } => {
                let alvo_off = if let Some(off) = codegen.codigo_rotulos().get(alvo) {
                    *off as i64
                } else if let Some(off) = plt_off_map.get(alvo) {
                    (off_plt + *off) as i64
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
            crate::native_asm::Fixup::StringImm { pos, offset } => {
                if *pos + 8 > texto.len() {
                    return Err("fixup de string fora do código".to_string());
                }
                let endereco = virtext(off_cstring) + *offset as u64;
                texto[*pos..*pos + 8].copy_from_slice(&endereco.to_le_bytes());
            }
            crate::native_asm::Fixup::BssImm { pos, offset } => {
                if *pos + 8 > texto.len() {
                    return Err("fixup de global fora do código".to_string());
                }
                let endereco = base_data + off_bss as u64 + *offset as u64;
                texto[*pos..*pos + 8].copy_from_slice(&endereco.to_le_bytes());
            }
            crate::native_asm::Fixup::CodeImm { pos, alvo } => {
                if *pos + 8 > texto.len() {
                    return Err("fixup de rótulo fora do código".to_string());
                }
                let off = *codegen.codigo_rotulos().get(alvo)
                    .ok_or_else(|| format!("rótulo '{}' não definido", alvo))?;
                let endereco = virtext(off) ;
                texto[*pos..*pos + 8].copy_from_slice(&endereco.to_le_bytes());
            }
        }
    }

    // Corrige os stubs `jmp qword ptr [rip + disp32]` para apontarem às
    // entradas __la_symbol_ptr correspondentes.
    for (i, _ext) in externas.iter().enumerate() {
        let stub_va = virtext(off_plt + i * 16);
        let ptr_va = base_data + off_la_ptr as u64 + (i * 8) as u64;
        let disp = ptr_va as i64 - (stub_va as i64 + 6);
        if disp < i32::MIN as i64 || disp > i32::MAX as i64 {
            return Err("stub Mach-O fora do alcance de disp32".to_string());
        }
        plt[i * 16 + 2..i * 16 + 6].copy_from_slice(&(disp as i32).to_le_bytes());
    }

    // Tabela de símbolos: indefinidos primeiro (índices 0..n_undef), depois
    // símbolos definidos.
    let mut strtab = vec![0u8];
    let mut syms = Vec::new();
    let mut n_undef: u32 = 0;
    let mut n_global: u32 = 0;
    // Symbols in Mach-O follow the C convention with an underscore prefix
    // (`_write`, `_exit`). The bind opcodes below use the same names.
    for ext in externas.iter() {
        let nome_macho = format!("_{}", ext.nome);
        let nome_off = adicionar_nome_strtab(&mut strtab, &nome_macho);
        syms.extend_from_slice(&nome_off.to_le_bytes());
        syms.push(0x01); // N_EXT | N_UNDF
        syms.push(0x00); // NO_SECT
        syms.extend_from_slice(&0u16.to_le_bytes());
        syms.extend_from_slice(&0u64.to_le_bytes());
        n_undef += 1;
    }
    let text_sect_idx = 1u8;
    let mut definir = |nome: &str, off: usize, strtab: &mut Vec<u8>, syms: &mut Vec<u8>| {
        let nome_off = adicionar_nome_strtab(strtab, nome);
        syms.extend_from_slice(&nome_off.to_le_bytes());
        syms.push(0x0E); // N_SECT | N_EXT
        syms.push(text_sect_idx);
        syms.extend_from_slice(&0u16.to_le_bytes());
        syms.extend_from_slice(&virtext(off).to_le_bytes());
    };
    for nome in codegen.rotinas_auxiliares() {
        if let Some(off) = codegen.codigo_rotulos().get(nome) {
            definir(nome, *off, &mut strtab, &mut syms);
            n_global += 1;
        }
    }
    for nome in codegen.funcoes_definidas() {
        if let Some(off) = codegen.codigo_rotulos().get(nome) {
            definir(nome, *off, &mut strtab, &mut syms);
            n_global += 1;
        }
    }
    if let Some(off) = codegen.codigo_rotulos().get("main") {
        definir("main", *off, &mut strtab, &mut syms);
        n_global += 1;
    }

    // Tabela de símbolos indiretos (um índice por slot de __la_symbol_ptr).
    let mut indirect = Vec::with_capacity(n_ext * 4);
    for i in 0..n_undef {
        indirect.extend_from_slice(&i.to_le_bytes());
    }

    // Opcodes de bind do dyld (vinculação não-lazy a /usr/lib/libSystem.B.dylib,
    // ordinal 1): para cada símbolo externo, preenche o slot __la_symbol_ptr.
    fn uleb128(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let mut b = (v & 0x7f) as u8;
            v >>= 7;
            if v != 0 { b |= 0x80; }
            out.push(b);
            if v == 0 { break; }
        }
    }
    let mut bind = Vec::new();
    for (i, ext) in externas.iter().enumerate() {
        // O dyld espera o nome com underscore, como na convenção C (_write).
        let nome_macho = format!("_{}", ext.nome);
        // SET_TYPE_IMM (POINTER = 1) | 0x50
        bind.push(0x50 | 1);
        // SET_DYLIB_ORDINAL_IMM (ordinal 1 = libSystem) | 0x10
        bind.push(0x10 | 1);
        // SET_SYMBOL_TRAILING_FLAGS_IMM = 0x40: string C seguida de flags.
        bind.push(0x40);
        bind.extend_from_slice(nome_macho.as_bytes());
        bind.push(0); // flags = 0
        // SET_SEGMENT_AND_OFFSET_ULEB (segmento 2 = __DATA) | 0x70
        bind.push(0x70 | 2);
        uleb128((off_la_ptr + i * 8) as u64, &mut bind);
        // DO_BIND
        bind.push(0x90);
    }
    bind.push(0x00); // BIND_OPCODE_DONE

    let symoff = linkedit_fileoff as u32;
    let stroff = symoff + syms.len() as u32;
    let indirectsymoff = stroff + strtab.len() as u32;
    let dyld_bind_off = indirectsymoff + indirect.len() as u32;
    let linkedit_size = (dyld_bind_off as usize + bind.len()) - linkedit_fileoff;

    // ---------- Cabeçalho ----------
    let mut saida = Vec::with_capacity(linkedit_fileoff + linkedit_size);
    saida.extend_from_slice(&0xfeedfacfu32.to_le_bytes()); // MH_MAGIC_64
    saida.extend_from_slice(&0x01000007u32.to_le_bytes()); // CPU_TYPE_X86_64
    saida.extend_from_slice(&3u32.to_le_bytes()); // CPU_SUBTYPE_X86_64_ALL
    saida.extend_from_slice(&2u32.to_le_bytes()); // MH_EXECUTE
    saida.extend_from_slice(&ncmds.to_le_bytes());
    saida.extend_from_slice(&(sizeofcmds as u32).to_le_bytes());
    saida.extend_from_slice(&0x00000085u32.to_le_bytes()); // flags
    saida.extend_from_slice(&0u32.to_le_bytes()); // reserved

    // ---------- Load commands ----------
    // __PAGEZERO (obrigatório em executáveis de 64 bits no macOS).
    {
        let mut b = Vec::with_capacity(cmd_pagezero_size as usize);
        b.extend_from_slice(&0x19u32.to_le_bytes()); // LC_SEGMENT_64
        b.extend_from_slice(&cmd_pagezero_size.to_le_bytes());
        let mut segname = [0u8; 16]; segname[..10].copy_from_slice(b"__PAGEZERO");
        b.extend_from_slice(&segname);
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&BASE.to_le_bytes());
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(b.len(), cmd_pagezero_size as usize);
        saida.extend_from_slice(&b);
    }

    // __TEXT.
    {
        let mut b = Vec::with_capacity(cmd_text_size as usize);
        b.extend_from_slice(&0x19u32.to_le_bytes());
        b.extend_from_slice(&cmd_text_size.to_le_bytes());
        let mut segname = [0u8; 16]; segname[..6].copy_from_slice(b"__TEXT");
        b.extend_from_slice(&segname);
        b.extend_from_slice(&BASE.to_le_bytes());
        b.extend_from_slice(&(alinhar(fileoff_text + text_total, 4096) as u64).to_le_bytes());
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&((fileoff_text + text_total) as u64).to_le_bytes());
        b.extend_from_slice(&7u32.to_le_bytes());
        b.extend_from_slice(&5u32.to_le_bytes()); // r-x
        b.extend_from_slice(&(nsects_text as u32).to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());

        let mut sec = |nome: &[u8], addr: u64, size: u64, offset: u32, align: u32, flags: u32| {
            let mut sn = [0u8; 16]; sn[..nome.len()].copy_from_slice(nome);
            let mut sg = [0u8; 16]; sg[..6].copy_from_slice(b"__TEXT");
            b.extend_from_slice(&sn);
            b.extend_from_slice(&sg);
            b.extend_from_slice(&addr.to_le_bytes());
            b.extend_from_slice(&size.to_le_bytes());
            b.extend_from_slice(&offset.to_le_bytes());
            b.extend_from_slice(&align.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes()); // reloff
            b.extend_from_slice(&0u32.to_le_bytes()); // nreloc
            b.extend_from_slice(&flags.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes()); // reserved1
            b.extend_from_slice(&0u32.to_le_bytes()); // reserved2
            b.extend_from_slice(&0u32.to_le_bytes()); // reserved3
        };
        sec(b"__text", virtext(off_text), text_len as u64, fileoff_text as u32, 0, 0x80000400); // S_ATTR_PURE_INSTRUCTIONS|S_ATTR_SOME_INSTRUCTIONS
        if cstring_len > 0 {
            sec(b"__cstring", virtext(off_cstring), cstring_len as u64,
                (fileoff_text + off_cstring) as u32, 1, 0);
        }
        assert_eq!(b.len(), cmd_text_size as usize);
        saida.extend_from_slice(&b);
    }

    // __DATA.
    {
        let mut b = Vec::with_capacity(cmd_data_size as usize);
        b.extend_from_slice(&0x19u32.to_le_bytes());
        b.extend_from_slice(&cmd_data_size.to_le_bytes());
        let mut segname = [0u8; 16]; segname[..6].copy_from_slice(b"__DATA");
        b.extend_from_slice(&segname);
        b.extend_from_slice(&base_data.to_le_bytes());
        b.extend_from_slice(&(data_vmsize as u64).to_le_bytes());
        b.extend_from_slice(&(fileoff_data as u64).to_le_bytes());
        b.extend_from_slice(&(data_file_size as u64).to_le_bytes());
        b.extend_from_slice(&7u32.to_le_bytes());
        b.extend_from_slice(&3u32.to_le_bytes()); // rw-
        b.extend_from_slice(&(nsects_data as u32).to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());

        let mut sec = |nome: &[u8], addr: u64, size: u64, offset: u32, flags: u32, reserved1: u32| {
            let mut sn = [0u8; 16]; sn[..nome.len()].copy_from_slice(nome);
            let mut sg = [0u8; 16]; sg[..6].copy_from_slice(b"__DATA");
            b.extend_from_slice(&sn);
            b.extend_from_slice(&sg);
            b.extend_from_slice(&addr.to_le_bytes());
            b.extend_from_slice(&size.to_le_bytes());
            b.extend_from_slice(&offset.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes()); // align
            b.extend_from_slice(&0u32.to_le_bytes()); // reloff
            b.extend_from_slice(&0u32.to_le_bytes()); // nreloc
            b.extend_from_slice(&flags.to_le_bytes());
            b.extend_from_slice(&reserved1.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
        };
        if data_len > 0 {
            sec(b"__data", base_data + off_data as u64, data_len as u64,
                (fileoff_data + off_data) as u32, 0, 0);
        }
        if bss_len > 0 {
            sec(b"__bss", base_data + off_bss as u64, bss_len as u64,
                (fileoff_data + off_bss) as u32, 0x1, 0); // S_ZEROFILL
        }
        if n_ext > 0 {
            // S_NON_LAZY_SYMBOL_POINTERS = 0x6; reserved1 = índice na tabela indireta.
            sec(b"__la_symbol_ptr", base_data + off_la_ptr as u64, la_ptr_len as u64,
                (fileoff_data + off_la_ptr) as u32, 0x6, 0);
        }
        assert_eq!(b.len(), cmd_data_size as usize);
        saida.extend_from_slice(&b);
    }

    // __LINKEDIT (tabela de símbolos, indireta e opcodes de bind).
    {
        let mut b = Vec::with_capacity(cmd_linkedit_size as usize);
        b.extend_from_slice(&0x19u32.to_le_bytes());
        b.extend_from_slice(&cmd_linkedit_size.to_le_bytes());
        let mut segname = [0u8; 16]; segname[..10].copy_from_slice(b"__LINKEDIT");
        b.extend_from_slice(&segname);
        b.extend_from_slice(&base_linkedit.to_le_bytes());
        b.extend_from_slice(&(alinhar(linkedit_size, 4096) as u64).to_le_bytes());
        b.extend_from_slice(&(linkedit_fileoff as u64).to_le_bytes());
        b.extend_from_slice(&(linkedit_size as u64).to_le_bytes());
        b.extend_from_slice(&1u32.to_le_bytes()); // maxprot r--
        b.extend_from_slice(&1u32.to_le_bytes()); // initprot r--
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(b.len(), cmd_linkedit_size as usize);
        saida.extend_from_slice(&b);
    }

    // LC_MAIN: dyld inicializa libSystem e chama main.
    let off_main = codegen.codigo_rotulos().get("main")
        .copied()
        .ok_or_else(|| "rótulo 'main' não encontrado".to_string())?;
    let entryoff = (fileoff_text + off_main) as u64;
    {
        let mut b = Vec::with_capacity(cmd_main_size as usize);
        b.extend_from_slice(&0x8000_0028u32.to_le_bytes()); // LC_MAIN
        b.extend_from_slice(&cmd_main_size.to_le_bytes());
        b.extend_from_slice(&entryoff.to_le_bytes());
        b.extend_from_slice(&0u64.to_le_bytes());
        saida.extend_from_slice(&b);
    }

    // LC_LOAD_DYLINKER /usr/lib/dyld.
    {
        let nome = b"/usr/lib/dyld\0";
        let cmdsize = alinhar(12 + nome.len(), 8) as u32;
        let mut b = Vec::with_capacity(cmdsize as usize);
        b.extend_from_slice(&0x0eu32.to_le_bytes());
        b.extend_from_slice(&cmdsize.to_le_bytes());
        b.extend_from_slice(&12u32.to_le_bytes());
        b.extend_from_slice(nome);
        b.resize(cmdsize as usize, 0);
        saida.extend_from_slice(&b);
    }

    // LC_LOAD_DYLIB /usr/lib/libSystem.B.dylib.
    {
        let nome = b"/usr/lib/libSystem.B.dylib\0";
        let cmdsize = alinhar(24 + nome.len(), 8) as u32;
        let mut b = Vec::with_capacity(cmdsize as usize);
        b.extend_from_slice(&0x0cu32.to_le_bytes());
        b.extend_from_slice(&cmdsize.to_le_bytes());
        b.extend_from_slice(&24u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(nome);
        b.resize(cmdsize as usize, 0);
        saida.extend_from_slice(&b);
    }

    // LC_SYMTAB.
    {
        let mut b = Vec::with_capacity(cmd_st_size as usize);
        b.extend_from_slice(&0x02u32.to_le_bytes());
        b.extend_from_slice(&cmd_st_size.to_le_bytes());
        b.extend_from_slice(&symoff.to_le_bytes());
        b.extend_from_slice(&(n_undef + n_global).to_le_bytes());
        b.extend_from_slice(&stroff.to_le_bytes());
        b.extend_from_slice(&(strtab.len() as u32).to_le_bytes());
        saida.extend_from_slice(&b);
    }

    // LC_DYSYMTAB.
    {
        let mut b = Vec::with_capacity(cmd_dyst_size as usize);
        b.extend_from_slice(&0x0bu32.to_le_bytes());
        b.extend_from_slice(&cmd_dyst_size.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());        // ilocalsym
        b.extend_from_slice(&0u32.to_le_bytes());        // nlocalsym
        b.extend_from_slice(&n_undef.to_le_bytes());     // iextdefsym
        b.extend_from_slice(&n_global.to_le_bytes());    // nextdefsym
        b.extend_from_slice(&0u32.to_le_bytes());        // iundefsym
        b.extend_from_slice(&n_undef.to_le_bytes());     // nundefsym
        for _ in 0..6 { b.extend_from_slice(&0u32.to_le_bytes()); } // toc..extrefsyms
        b.extend_from_slice(&indirectsymoff.to_le_bytes());
        b.extend_from_slice(&(n_undef as u32).to_le_bytes()); // nindirectsyms
        b.extend_from_slice(&0u32.to_le_bytes()); // extreloff
        b.extend_from_slice(&0u32.to_le_bytes()); // nextrel
        b.extend_from_slice(&0u32.to_le_bytes()); // locreloff
        b.extend_from_slice(&0u32.to_le_bytes()); // nlocrel
        assert_eq!(b.len(), cmd_dyst_size as usize);
        saida.extend_from_slice(&b);
    }

    // LC_DYLD_INFO_ONLY (opcodes de bind para os símbolos externos).
    {
        let mut b = Vec::with_capacity(cmd_dyld_info_size as usize);
        b.extend_from_slice(&0x8000_0022u32.to_le_bytes());
        b.extend_from_slice(&cmd_dyld_info_size.to_le_bytes());
        // rebase_off/rebase_size, bind_off/bind_size, weak_bind_off/weak_bind_size,
        // lazy_bind_off/lazy_bind_size, export_off/export_size.
        b.extend_from_slice(&0u32.to_le_bytes()); // rebase_off
        b.extend_from_slice(&0u32.to_le_bytes()); // rebase_size
        b.extend_from_slice(&dyld_bind_off.to_le_bytes()); // bind_off
        b.extend_from_slice(&(bind.len() as u32).to_le_bytes()); // bind_size
        for _ in 0..6 { b.extend_from_slice(&0u32.to_le_bytes()); } // weak/lazy/export
        assert_eq!(b.len(), cmd_dyld_info_size as usize);
        saida.extend_from_slice(&b);
    }

    // ---------- Conteúdo ----------
    saida.extend_from_slice(&texto);
    while saida.len() < fileoff_text + off_plt { saida.push(0); }
    saida.extend_from_slice(&plt);
    while saida.len() < fileoff_text + off_cstring { saida.push(0); }
    if cstring_len > 0 { saida.extend_from_slice(rodata); }
    while saida.len() < fileoff_data { saida.push(0); }
    saida.extend_from_slice(dados);
    while saida.len() < fileoff_data + off_la_ptr { saida.push(0); }
    saida.resize(fileoff_data + data_file_size, 0); // __la_symbol_ptr iniciado em zero
    while saida.len() < linkedit_fileoff { saida.push(0); }
    saida.extend_from_slice(&syms);
    saida.extend_from_slice(&strtab);
    saida.extend_from_slice(&indirect);
    saida.extend_from_slice(&bind);

    Ok(saida)
}

// ========================================================================
// PE32+ (Windows x86_64)
// ========================================================================

pub struct Pe64Backend;

impl Backend for Pe64Backend {
    fn nome(&self) -> &'static str { "PE32+ Windows x86_64" }
    fn montar(&self, codegen: &NativeCodegen, entrada: &str) -> Result<Vec<u8>, String> {
        montar_pe64(codegen, entrada)
    }
}

fn montar_pe64(codegen: &NativeCodegen, _entrada: &str) -> Result<Vec<u8>, String> {
    if !codegen.esta_finalizado() {
        return Err("gerador nativo não finalizado".to_string());
    }

    let mut texto = codegen.codigo_bytes().to_vec();
    let rodata = codegen.rodata_bytes();
    let dados = codegen.dados_bytes();
    let bss_size = codegen.tamanho_bss();
    let externas = codegen.externas();
    let tem_externas = !externas.is_empty();

    const BASE: u64 = 0x1400_0000; // imagem não-PIE padrão no Windows x64

    let text_len = texto.len();
    let rdata_len = rodata.len();
    let data_len = dados.len();
    let bss_len = bss_size as usize;

    // Alinhamentos PE.
    const FILE_ALIGN: u64 = 512;
    const SEC_ALIGN: u64 = 0x1000;

    fn alinhar_arquivo(v: u64) -> u64 { alinhar(v as usize, FILE_ALIGN as usize) as u64 }
    fn alinhar_secao(v: u64) -> u64 { alinhar(v as usize, SEC_ALIGN as usize) as u64 }

    // Tamanhos virtuais das seções.
    let vsize_text = alinhar_secao(text_len as u64);
    let vsize_rdata = alinhar_secao(rdata_len as u64);
    let vsize_data = alinhar_secao(data_len as u64);
    let vsize_bss = alinhar_secao(bss_len as u64);

    // Offsets virtuais (RVAs).
    let rva_text = SEC_ALIGN; // após o cabeçalho
    let rva_rdata = rva_text + vsize_text;
    let rva_data = rva_rdata + vsize_rdata;
    let rva_bss = rva_data + vsize_data;
    let size_of_image = rva_bss + vsize_bss;

    // Aplica os fixups (o PE é não-PIE: endereços absolutos com ImageBase fixo).
    {
        let va_text = BASE + rva_text;
        let va_rdata = BASE + rva_rdata;
        let va_bss = BASE + rva_bss;
        let plt_off_map = codegen.rotulos_plt();
        for fixup in codegen.codigo_fixups() {
            match fixup {
                crate::native_asm::Fixup::Rel32 { pos, alvo } => {
                    let alvo_off = if let Some(off) = codegen.codigo_rotulos().get(alvo) {
                        *off as i64
                    } else if let Some(off) = plt_off_map.get(alvo) {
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
                crate::native_asm::Fixup::StringImm { pos, offset } => {
                    if *pos + 8 > texto.len() {
                        return Err("fixup de string fora do código".to_string());
                    }
                    let endereco = va_rdata + *offset as u64;
                    texto[*pos..*pos + 8].copy_from_slice(&endereco.to_le_bytes());
                }
                crate::native_asm::Fixup::BssImm { pos, offset } => {
                    if *pos + 8 > texto.len() {
                        return Err("fixup de global fora do código".to_string());
                    }
                    let endereco = va_bss + *offset as u64;
                    texto[*pos..*pos + 8].copy_from_slice(&endereco.to_le_bytes());
                }
                crate::native_asm::Fixup::CodeImm { pos, alvo } => {
                    if *pos + 8 > texto.len() {
                        return Err("fixup de rótulo fora do código".to_string());
                    }
                    let off = *codegen.codigo_rotulos().get(alvo)
                        .ok_or_else(|| format!("rótulo '{}' não definido", alvo))?;
                    let endereco = va_text + off as u64;
                    texto[*pos..*pos + 8].copy_from_slice(&endereco.to_le_bytes());
                }
            }
        }
    }

    // Offsets no arquivo.
    let off_text = alinhar_arquivo(SEC_ALIGN as u64);
    let off_rdata = off_text + alinhar_arquivo(text_len as u64);
    let off_data = off_rdata + alinhar_arquivo(rdata_len as u64);

    let size_of_headers = alinhar_arquivo(
        64 // DOS header
        + 4 // PE signature
        + 20 // COFF header
        + 240 // Optional header PE32+
        + 4 * 4 // 4 seções: .text, .rdata, .data, .bss (40 bytes cada)
    );

    // ---------- Entrada ----------
    let off_main = codegen.codigo_rotulos().get("main")
        .copied()
        .ok_or_else(|| "rótulo 'main' não encontrado".to_string())?;
    let entry_rva = rva_text + off_main as u64;

    // ---------- DOS Header ----------
    let mut saida = Vec::new();
    saida.extend_from_slice(b"MZ"); // e_magic
    saida.extend_from_slice(&[0u8; 58]); // resto do DOS header (zerado)
    // e_lfanew será preenchido depois.

    // ---------- PE Signature ----------
    saida.extend_from_slice(b"PE\0\0");

    // ---------- COFF Header ----------
    let n_secoes: u16 = 4;
    saida.extend_from_slice(&0x8664u16.to_le_bytes()); // Machine: x64
    saida.extend_from_slice(&n_secoes.to_le_bytes()); // NumberOfSections
    saida.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    saida.extend_from_slice(&0u32.to_le_bytes()); // PointerToSymbolTable
    saida.extend_from_slice(&0u32.to_le_bytes()); // NumberOfSymbols
    let optional_header_size = 240u16;
    saida.extend_from_slice(&optional_header_size.to_le_bytes()); // SizeOfOptionalHeader
    let characteristics: u32 = 0x0002 | 0x0020 | 0x2000; // EXECUTABLE_IMAGE | DLLCHARACTERISTICS | LARGE_ADDRESS_AWARE
    saida.extend_from_slice(&characteristics.to_le_bytes()); // Characteristics

    // ---------- Optional Header (PE32+) ----------
    saida.extend_from_slice(&0x20bu16.to_le_bytes()); // Magic: PE32+
    saida.extend_from_slice(&[14u8, 3u8]); // Major/Minor Linker Version
    saida.extend_from_slice(&0u32.to_le_bytes()); // SizeOfCode
    saida.extend_from_slice(&0u32.to_le_bytes()); // SizeOfInitializedData
    saida.extend_from_slice(&0u32.to_le_bytes()); // SizeOfUninitializedData
    saida.extend_from_slice(&(entry_rva as u32).to_le_bytes()); // AddressOfEntryPoint
    saida.extend_from_slice(&(rva_text as u32).to_le_bytes()); // BaseOfCode
    // (sem BaseOfData no PE32+)
    saida.extend_from_slice(&BASE.to_le_bytes()); // ImageBase
    saida.extend_from_slice(&SEC_ALIGN.to_le_bytes()); // SectionAlignment
    saida.extend_from_slice(&FILE_ALIGN.to_le_bytes()); // FileAlignment
    saida.extend_from_slice(&[10u8, 0u8]); // Major/Minor OS Version
    saida.extend_from_slice(&[0u8, 0u8]); // Major/Minor Image Version
    saida.extend_from_slice(&[0u8, 0u8]); // Major/Minor Subsystem Version
    saida.extend_from_slice(&0u32.to_le_bytes()); // Win32VersionValue
    saida.extend_from_slice(&(size_of_image as u32).to_le_bytes()); // SizeOfImage
    saida.extend_from_slice(&(size_of_headers as u32).to_le_bytes()); // SizeOfHeaders
    saida.extend_from_slice(&0u32.to_le_bytes()); // CheckSum
    saida.extend_from_slice(&3u16.to_le_bytes()); // Subsystem: Windows CUI
    saida.extend_from_slice(&0u16.to_le_bytes()); // DllCharacteristics
    saida.extend_from_slice(&0x100000u64.to_le_bytes()); // SizeOfStackReserve
    saida.extend_from_slice(&0x1000u64.to_le_bytes()); // SizeOfStackCommit
    saida.extend_from_slice(&0x100000u64.to_le_bytes()); // SizeOfHeapReserve
    saida.extend_from_slice(&0x1000u64.to_le_bytes()); // SizeOfHeapCommit
    saida.extend_from_slice(&0u32.to_le_bytes()); // LoaderFlags
    saida.extend_from_slice(&16u32.to_le_bytes()); // NumberOfRvaAndSizes

    // Data directories (16 entradas de 8 bytes cada = 128 bytes).
    // Para agora, deixamos todas zeradas (sem imports, sem exception, etc.).
    for _ in 0..16 {
        saida.extend_from_slice(&0u64.to_le_bytes());
    }

    // ---------- Section Table ----------
    // .text
    let sec_text = secao_pe(b".text", vsize_text, rva_text, text_len as u32, off_text as u32, 0x60000020); // CODE | EXECUTE | READ
    // .rdata
    let sec_rdata = secao_pe(b".rdata", vsize_rdata, rva_rdata, rdata_len as u32, off_rdata as u32, 0x40000040); // INITIALIZED_DATA | READ
    // .data
    let sec_data = secao_pe(b".data", vsize_data, rva_data, data_len as u32, off_data as u32, 0xC0000040); // INITIALIZED_DATA | WRITE | READ
    // .bss
    let sec_bss = secao_pe(b".bss", vsize_bss, rva_bss, 0, 0, 0xC0000080); // UNINITIALIZED_DATA | WRITE | READ

    for sec in [sec_text, sec_rdata, sec_data, sec_bss] {
        saida.extend_from_slice(&sec);
    }

    // Preencher e_lfanew (offset do cabeçalho PE).
    let pe_offset = 64u32;
    saida[60..64].copy_from_slice(&pe_offset.to_le_bytes());

    // ---------- Conteúdo das seções ----------
    // Garantir tamanho até off_text com zeros.
    while saida.len() < off_text as usize {
        saida.push(0);
    }
    saida.extend_from_slice(&texto);

    // Padding até off_rdata.
    while saida.len() < off_rdata as usize {
        saida.push(0);
    }
    saida.extend_from_slice(rodata);

    // Padding até off_data.
    while saida.len() < off_data as usize {
        saida.push(0);
    }
    saida.extend_from_slice(dados);

    Ok(saida)
}

fn secao_pe(
    nome: &[u8],
    vsize: u64,
    rva: u64,
    fsize: u32,
    foffset: u32,
    caracteristicas: u32,
) -> [u8; 40] {
    let mut s = [0u8; 40];
    s[..nome.len().min(8)].copy_from_slice(&nome[..nome.len().min(8)]);
    s[8..12].copy_from_slice(&(vsize as u32).to_le_bytes()); // VirtualSize
    s[12..16].copy_from_slice(&(rva as u32).to_le_bytes()); // VirtualAddress
    s[16..20].copy_from_slice(&fsize.to_le_bytes()); // SizeOfRawData
    s[20..24].copy_from_slice(&(foffset as u32).to_le_bytes()); // PointerToRawData
    s[24..28].copy_from_slice(&0u32.to_le_bytes()); // PointerToRelocations
    s[28..32].copy_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    s[32..34].copy_from_slice(&0u16.to_le_bytes()); // NumberOfRelocations
    s[34..36].copy_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    s[36..40].copy_from_slice(&caracteristicas.to_le_bytes()); // Characteristics
    s
}

/// Função de conveniência: escolhe o backend pelo formato e monta o binário.
pub fn montar_para_formato(
    formato: FormatoObjeto,
    codegen: &NativeCodegen,
    entrada: &str,
) -> Result<Vec<u8>, String> {
    let backend: Box<dyn Backend> = match formato {
        FormatoObjeto::Elf64 => Box::new(Elf64Backend),
        FormatoObjeto::Macho64 => Box::new(Macho64Backend),
        FormatoObjeto::Pe64 => Box::new(Pe64Backend),
    };
    backend.montar(codegen, entrada)
}
