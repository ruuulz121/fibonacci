//! Testes de integração v0.9.0: traits e `impl` (generics/traits).
//!
//! Cobre: `trait Nome { ... }`, `impl Trait for Tipo { ... }` (com e sem
//! `self`), método com argumentos e retorno, e múltiplos impls de um mesmo
//! trait para tipos diferentes — tudo rodando na VM (`fib run`).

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
        "fib_traits_{}_{}_{}.fib",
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

// trait com `self` + `impl Trait for Tipo`
#[test]
fn trait_com_self_e_impl_for() {
    let fonte = r#"
package t;
trait Desenhavel {
    fn desenhar(self): Unit;
}
struct Quadrado { lado: i32 };
impl Desenhavel for Quadrado {
    fn desenhar(self): Unit {
        print("quadrado lado ");
        print(self.lado);
        print("\n");
    }
}
fn main(): Unit {
    let q = Quadrado { lado: 2 };
    q.desenhar();
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "quadrado lado 2");
}

// múltiplos impls de um mesmo trait para tipos diferentes
#[test]
fn multiplos_impls_mesmo_trait() {
    let fonte = r#"
package t;
trait Calculavel {
    fn calcular(self, y: i32): i32;
}
struct Soma { base: i32 };
struct Mult { fator: i32 };
impl Calculavel for Soma {
    fn calcular(self, y: i32): i32 {
        return self.base + y;
    }
}
impl Calculavel for Mult {
    fn calcular(self, y: i32): i32 {
        return self.fator * y;
    }
}
fn main(): Unit {
    let a = Soma { base: 10 };
    let b = Mult { fator: 3 };
    print(a.calcular(5));
    print(" ");
    print(b.calcular(5));
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "15 15");
}

// método com argumento + retorno dentro de `async fn`
#[test]
fn metodo_dentro_de_async() {
    let fonte = r#"
package t;
struct Contador { total: i32 };
impl Contador {
    fn somar(self, n: i32): i32 {
        return self.total + n;
    }
}
async fn dublar(c: Contador): i32 {
    return c.somar(1) * 2;
}
fn main(): Unit {
    let c = Contador { total: 20 };
    print(c.somar(5));
    print("\n");
    let r = await dublar(c);
    print(r);
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "25\n42");
}

// impl inerente (sem `for`) também funciona
#[test]
fn impl_inerente() {
    let fonte = r#"
package t;
struct Conta { saldo: i32 };
impl Conta {
    fn depositar(self, valor: i32): i32 {
        return self.saldo + valor;
    }
}
fn main(): Unit {
    let c = Conta { saldo: 100 };
    print(c.depositar(50));
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "150");
}
