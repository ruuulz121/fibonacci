//! Testes de integração v0.8.0: concatenação de strings com `+`.
//!
//! Antes da v0.8.0, `string + string` falhava no verificador de tipos
//! ("Operadores aritméticos exigem tipos numéricos"), embora a documentação
//! usasse concatenação em exemplos.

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
        "fib_strings_{}_{}_{}.fib",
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
fn concatenacao_simples() {
    let fonte = r#"
package t;
fn main(): Unit {
    let s = "a" + "b";
    print(s);
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "ab");
}

#[test]
fn concatenacao_em_cadeia() {
    let fonte = r#"
package t;
fn saudacao(nome: string): string {
    return "Olá, " + nome + "!";
}
fn main(): Unit {
    print(saudacao("mundo"));
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "Olá, mundo!");
}

#[test]
fn string_mais_numero() {
    let fonte = r#"
package t;
fn main(): Unit {
    let s = "valor: " + inteiro_para_string(42);
    print(s);
    print("\n");
    let t = "n: " + 7;
    print(t);
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "valor: 42\nn: 7");
}
