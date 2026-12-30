//! Testes de integração de ponto flutuante f32/f64 na VM (v0.7.0).
//!
//! Executados com `cargo test` usando o binário `fib` compilado pelo Cargo.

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
        "fib_float_teste_{}_{}_{}.fib",
        std::process::id(),
        n,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let mut f = std::fs::File::create(&arquivo).expect("criar arquivo temporário");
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
fn float_aritmetica_basica() {
    let fonte = r#"
package t;
fn main(): Unit {
    let a: f64 = 6.0;
    let b: f64 = 2.0;
    print(a + b); print("|");
    print(a - b); print("|");
    print(a * b); print("|");
    print(a / b); print("|");
    print(a % b); print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "execução falhou: {}", stderr);
    assert_eq!(stdout.trim(), "8|4|12|3|0");
}

#[test]
fn float_promocao_mista_com_inteiro() {
    let fonte = r#"
package t;
fn main(): Unit {
    let x: f64 = 2.5 + 3;
    print(x); print("|");
    let y: f64 = 10.0 / 4;
    print(y); print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "execução falhou: {}", stderr);
    assert_eq!(stdout.trim(), "5.5|2.5");
}

#[test]
fn float_comparacoes() {
    let fonte = r#"
package t;
fn main(): Unit {
    let x: f64 = 3.14;
    if x > 3.0 { print("maior|"); }
    if x < 4.0 { print("menor|"); }
    if x == 3.14 { print("igual|"); }
    if x != 2.0 { print("diferente"); }
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "execução falhou: {}", stderr);
    assert_eq!(stdout.trim(), "maior|menor|igual|diferente");
}

#[test]
fn float_em_funcoes_e_loops() {
    let fonte = r#"
package t;
fn quadrado(x: f64): f64 { return x * x; }
fn main(): Unit {
    print(quadrado(3.0)); print("|");
    let total: f64 = 0.0;
    let i: i32 = 0;
    while i < 4 {
        total = total + 1.25;
        i = i + 1;
    }
    print(total); print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "execução falhou: {}", stderr);
    assert_eq!(stdout.trim(), "9|5");
}

#[test]
fn float_formatacao_limpa() {
    let fonte = r#"
package t;
fn main(): Unit {
    print(0.1 + 0.2); print("|");
    print(3.14 + 2.0); print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "execução falhou: {}", stderr);
    assert_eq!(stdout.trim(), "0.3|5.14");
}

#[test]
fn float_negativo_e_f32() {
    let fonte = r#"
package t;
fn main(): Unit {
    let a: f64 = -7.5;
    print(a); print("|");
    let b: f32 = 2.5;
    print(b); print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "execução falhou: {}", stderr);
    assert_eq!(stdout.trim(), "-7.5|2.5");
}
