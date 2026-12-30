//! Testes de integração de Arrays e Structs na VM (v0.7.1).
//!
//! Verifica que os opcodes CriarArray, Indice, CriarEstrutura e
//! AcessoCampo executam corretamente (sem travar) usando o binário `fib`.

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
        "fib_arr_struct_{}_{}_{}.fib",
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
fn array_criacao_e_indexacao() {
    let fonte = r#"
package t;
fn main(): Unit {
    let a = [10, 20, 30, 40, 50];
    print(a[0]); print(",");
    print(a[2]); print(",");
    print(a[4]); print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "10,30,50");
}

#[test]
fn array_tamanho_e_empurrar() {
    let fonte = r#"
package t;
fn main(): Unit {
    let a = [1, 2, 3];
    print(array_tamanho(a)); print(",");
    let b = array_empurrar(a, 4);
    print(array_tamanho(b)); print(",");
    print(b[3]); print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "3,4,4");
}

#[test]
fn array_de_floats_e_strings() {
    let fonte = r#"
package t;
fn main(): Unit {
    let v = [1.5, 2.5, 3.5];
    print(v[1]); print(",");
    let n = ["Ana", "Bia"];
    print(n[0]); print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "2.5,Ana");
}

#[test]
fn struct_criacao_e_acesso_campos() {
    let fonte = r#"
package t;
struct Ponto { x: i32, y: i32 };
fn main(): Unit {
    let p = Ponto{x: 3, y: 7};
    print(p.x); print(",");
    print(p.y); print(",");
    print(p.x + p.y); print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "3,7,10");
}

#[test]
fn struct_campos_tipos_mistos() {
    let fonte = r#"
package t;
struct Pessoa { nome: string, idade: i32, altura: f64 };
fn main(): Unit {
    let p = Pessoa{nome: "Maria", idade: 30, altura: 1.65};
    print(p.nome); print(",");
    print(p.idade); print(",");
    print(p.altura); print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "Maria,30,1.65");
}

#[test]
fn array_indice_fora_dos_limites_erro_sem_travar() {
    let fonte = r#"
package t;
fn main(): Unit {
    let a = [1, 2];
    print(a[9]);
}
"#;
    let (ok, _stdout, stderr) = executar_fonte(fonte);
    assert!(!ok, "deveria falhar com índice fora dos limites");
    assert!(stderr.contains("fora dos limites") || stderr.contains("Erro"), "stderr: {}", stderr);
}

#[test]
fn struct_campo_inexistente_erro_sem_travar() {
    let fonte = r#"
package t;
struct P { x: i32 };
fn main(): Unit {
    let p = P{x: 1};
    print(p.y);
}
"#;
    let (ok, _stdout, _stderr) = executar_fonte(fonte);
    // O type checker pode pegar antes (erro de tipo) ou a VM em runtime;
    // em ambos os casos o programa NÃO deve travar.
    assert!(!ok, "deveria falhar em campo inexistente");
}
