//! Testes de integração da FFI C (v0.5.3).
//!
//! São executados com `cargo test` e usam o binário `fib` compilado pelo
//! próprio Cargo (`CARGO_BIN_EXE_fib`). Os testes de compilação nativa
//! verificam a estrutura básica do ELF64 gerado; a execução de binários
//! Linux deve ser feita em Linux x86_64.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn binario_fib() -> &'static str {
    env!("CARGO_BIN_EXE_fib")
}

fn caminho_exemplo(nome: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("exemplos")
        .join(nome)
}

fn arquivo_temporario(sufixo: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "fibonacci_teste_{}_{}_{}",
        std::process::id(),
        sufixo,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ))
}

#[test]
fn vm_executa_exemplo_ffi_c() {
    let exemplo = caminho_exemplo("ffi_c.fib");
    let saida = Command::new(binario_fib())
        .arg("run")
        .arg(&exemplo)
        .output()
        .expect("executar fib run");

    assert!(
        saida.status.success(),
        "fib run falhou: stdout={} stderr={}",
        String::from_utf8_lossy(&saida.stdout),
        String::from_utf8_lossy(&saida.stderr)
    );
    let stdout = String::from_utf8_lossy(&saida.stdout);
    assert!(stdout.contains("Ola do C via FFI!"), "stdout: {}", stdout);
    assert!(stdout.contains("17"), "stdout: {}", stdout);
    assert!(stdout.contains("42"), "stdout: {}", stdout);
    assert!(
        stdout.contains("printf: 20 + 22 = 42"),
        "stdout: {}",
        stdout
    );
}

#[test]
fn nativo_com_ffi_gera_elf_dinamico() {
    let exemplo = caminho_exemplo("ffi_c.fib");
    let saida_bin = arquivo_temporario("ffi_c");
    let resultado = Command::new(binario_fib())
        .arg("build-native")
        .arg(&exemplo)
        .arg("-o")
        .arg(&saida_bin)
        .output()
        .expect("executar fib build-native");

    assert!(
        resultado.status.success(),
        "fib build-native falhou: stdout={} stderr={}",
        String::from_utf8_lossy(&resultado.stdout),
        String::from_utf8_lossy(&resultado.stderr)
    );

    let bytes = fs::read(&saida_bin).expect("ler ELF gerado");
    let _ = fs::remove_file(&saida_bin);

    assert!(bytes.starts_with(b"\x7fELF"), "assinatura ELF ausente");
    assert_eq!(bytes[4], 2, "deve ser ELF64");
    assert_eq!(bytes[5], 1, "deve ser little-endian");
    assert!(
        contem(&bytes, b"libc.so.6"),
        "ELF dinâmico deve declarar libc.so.6"
    );
    assert!(contem(&bytes, b".dynsym"), "seção .dynsym ausente");
    assert!(contem(&bytes, b".rela.dyn"), "seção .rela.dyn ausente");
    assert!(contem(&bytes, b".plt"), "seção .plt ausente");
    assert!(
        contem(&bytes, b"/lib64/ld-linux-x86-64.so.2"),
        "interpretador dinâmico ausente"
    );
}

#[test]
fn nativo_sem_ffi_gera_elf_estatico() {
    let fonte = arquivo_temporario("estatico.fib");
    let saida_bin = arquivo_temporario("estatico");
    fs::write(
        &fonte,
        "package teste_estatico;\nfn main(): Unit {\n    println(7);\n}\n",
    )
    .expect("escrever fonte temporário");

    let resultado = Command::new(binario_fib())
        .arg("build-native")
        .arg(&fonte)
        .arg("-o")
        .arg(&saida_bin)
        .output()
        .expect("executar fib build-native");
    let _ = fs::remove_file(&fonte);

    assert!(
        resultado.status.success(),
        "fib build-native falhou: stdout={} stderr={}",
        String::from_utf8_lossy(&resultado.stdout),
        String::from_utf8_lossy(&resultado.stderr)
    );

    let bytes = fs::read(&saida_bin).expect("ler ELF gerado");
    let _ = fs::remove_file(&saida_bin);

    assert!(bytes.starts_with(b"\x7fELF"), "assinatura ELF ausente");
    assert!(contem(&bytes, b".rodata"), "seção .rodata ausente");
    assert!(
        !contem(&bytes, b"libc.so.6"),
        "ELF estático não deve depender de libc.so.6"
    );
    assert!(
        !contem(&bytes, b"/lib64/ld-linux-x86-64.so.2"),
        "ELF estático não deve ter interpretador dinâmico"
    );
}

fn contem(haystack: &[u8], agulha: &[u8]) -> bool {
    haystack.windows(agulha.len()).any(|janela| janela == agulha)
}
