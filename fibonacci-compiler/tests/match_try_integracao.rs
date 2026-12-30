//! Testes de integração de `match` e `try/handle` na VM (v0.7.3).
//!
//! Verifica que pattern matching e tratamento de erros funcionam corretamente.

use std::io::Write;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

fn binario_fib() -> &'static str {
    env!("CARGO_BIN_EXE_fib")
}

fn executar_fonte(codigo: &str) -> (bool, String, String) {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let arquivo = std::env::temp_dir().join(format!(
        "fib_match_try_{}_{}_{}.fib",
        std::process::id(),
        n,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let mut f = std::fs::File::create(&arquivo).expect("criar arquivo");
    f.write_all(codigo.as_bytes()).expect("escrever fonte");
    let resultado = Command::new(binario_fib())
        .arg("run")
        .arg(&arquivo)
        .output()
        .expect("executar fib run");
    let _ = std::fs::remove_file(&arquivo);
    (
        resultado.status.success(),
        String::from_utf8_lossy(&resultado.stdout).to_string(),
        String::from_utf8_lossy(&resultado.stderr).to_string(),
    )
}

#[test]
fn match_literal_simples() {
    let fonte = r#"
package t;
fn main(): Unit {
    match 1 {
        1 => print("um\n"),
        2 => print("dois\n"),
        _ => print("outro\n"),
    }
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "um");
}

#[test]
fn match_variavel_multiplos_padroes() {
    let fonte = r#"
package t;
fn main(): Unit {
    let x = 2;
    match x {
        1 => print("um\n"),
        2 => print("dois\n"),
        3 => print("tres\n"),
        _ => print("outro\n"),
    }
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "dois");
}

#[test]
fn match_curinga_ultimo_padrao() {
    let fonte = r#"
package t;
fn main(): Unit {
    let x = 1;
    match x {
        1 => print("um\n"),
        2 => print("dois\n"),
        _ => print("curinga\n"),
    }
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "um");
}

#[test]
fn match_ultimo_padrao_corresponde() {
    let fonte = r#"
package t;
fn main(): Unit {
    let x = 2;
    match x {
        1 => print("um\n"),
        2 => print("dois\n"),
    }
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "dois");
}

#[test]
fn try_executa_corpo() {
    let fonte = r#"
package t;
fn main(): Unit {
    try {
        print("dentro do try\n");
    } handle e => {
        print("handler\n");
    }
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert!(stdout.contains("dentro do try"), "stdout: {}", stdout);
}

#[test]
fn try_com_senao_executa_senao() {
    let fonte = r#"
package t;
fn main(): Unit {
    try {
        print("try\n");
    } handle e => {
        print("handler\n");
    } else {
        print("senao\n");
    }
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert!(stdout.contains("try"), "stdout: {}", stdout);
    // O senao não deve executar se o try foi bem-sucedido
    assert!(!stdout.contains("senao"), "senao não deveria executar: {}", stdout);
}

#[test]
fn match_e_try_combinados() {
    let fonte = r#"
package t;
fn main(): Unit {
    let x = 2;
    match x {
        1 => print("um\n"),
        2 => print("dois\n"),
        _ => print("outro\n"),
    }
    try {
        print("ok\n");
    } handle e => {
        print("erro\n");
    }
    print("fim\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert!(stdout.contains("dois"), "stdout: {}", stdout);
    assert!(stdout.contains("ok"), "stdout: {}", stdout);
    assert!(stdout.contains("fim"), "stdout: {}", stdout);
}
