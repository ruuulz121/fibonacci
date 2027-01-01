//! Testes de integração das closures (v0.21.0 na VM; v0.22.0 no nativo).
//!
//! Desde a v0.22.0 os dois backends suportam closures (células compartilhadas
//! no heap + chamada indireta no nativo) — a conformidade estrita VM/nativo
//! está em `conformidade_integracao.rs`. Estes testes cobrem a VM e o
//! caminho nativo individualmente.
//!
//! Semântica implementada (captura por referência, estilo upvalues):
//! - Lambda: `fn(params): tipo { corpo }` como expressão;
//! - Variáveis locais da função envolvente capturadas por closure viram
//!   **células compartilhadas** (`Rc<RefCell>` na VM) — leituras/escritas
//!   atravessam a célula; dois closures sobre a mesma variável compartilham
//!   estado (padrão contador);
//! - A célula vive no heap: a closure **sobrevive à morte do frame** que a
//!   criou (fábricas de closure funcionam);
//! - Closures aninhadas re-exportam capturas (lambda dentro de lambda
//!   alcança variáveis da função envolvente);
//! - Sombras: `let` dentro do lambda declara variável própria;
//! - Erros dentro de closure chamadas sob `try/handle` são capturados
//!   (unwinding entre frames, v0.20.0);
//! - Recursão via closure e closures `async` não são suportadas.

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
        "fib_closures_{}_{}_{}.fib",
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
fn lambda_simples() {
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn main(): Unit {
    let f = fn(x: i32): i32 { return x + 1; };
    print(f(41));
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "42", "stdout: {:?}", stdout);
}

#[test]
fn contador_compartilhado() {
    // Dois closures sobre a mesma variável: compartilham a célula —
    // `inc` soma, `le` lê o mesmo estado.
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn main(): Unit {
    let n = 0;
    let inc = fn(): i32 { n = n + 1; return n; };
    let le = fn(): i32 { return n; };
    print(inc());
    print(" ");
    print(inc());
    print(" ");
    print(le());
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "1 2 2", "stdout: {:?}", stdout);
}

#[test]
fn fabrica_sobrevive_ao_frame() {
    // A closure sai do escopo da fábrica e continua funcionando: a célula
    // vive no heap, não no frame morto.
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn contador(): fn(): i32 {
    let n = 0;
    return fn(): i32 {
        n = n + 1;
        return n;
    };
}
fn main(): Unit {
    let c = contador();
    print(c());
    print(" ");
    print(c());
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "1 2", "stdout: {:?}", stdout);
}

#[test]
fn ordem_superior_com_tipo_de_funcao() {
    // Anotação de tipo `fn(i32): i32` (parser de tipos de função, v0.21.0).
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn aplica(f: fn(i32): i32, x: i32): i32 {
    return f(x);
}
fn main(): Unit {
    print(aplica(fn(x: i32): i32 { return x * 3; }, 14));
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "42", "stdout: {:?}", stdout);
}

#[test]
fn captura_de_parametro() {
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn soma_parcial(a: i32): fn(i32): i32 {
    return fn(b: i32): i32 { return a + b; };
}
fn main(): Unit {
    let s10 = soma_parcial(10);
    print(s10(5));
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "15", "stdout: {:?}", stdout);
}

#[test]
fn erro_dentro_de_closure_capturado_pelo_handle() {
    // Erro dentro de closure chamada sob `try/handle`: capturado pelo
    // unwinding entre frames (v0.20.0).
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn main(): Unit {
    let f = fn(): i32 { return 1 / 0; };
    try {
        print(f());
    } handle e => {
        print("pegou: " + e + "\n");
    }
    print("fim\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert!(
        stdout.contains("pegou: Divisão por zero"),
        "stdout: {:?}",
        stdout
    );
    assert!(stdout.contains("fim"), "stdout: {:?}", stdout);
}

#[test]
fn lambda_aninhada_com_reexporte() {
    // Lambda dentro de lambda alcança variável da função envolvente: a
    // captura intermediária re-exporta (a célula viaja pelo frame do lambda
    // intermediário até o aninhado).
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn main(): Unit {
    let n = 0;
    let outer = fn(): fn(): i32 {
        n = n + 1;
        return fn(): i32 { return n * 100; };
    };
    let inner = outer();
    print(inner());
    print(" ");
    let inner2 = outer();
    print(inner2());
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "100 200", "stdout: {:?}", stdout);
}

#[test]
fn sombra_de_variavel_local() {
    // `let x` dentro do lambda declara variável própria; a externa não muda.
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn main(): Unit {
    let x = 100;
    let f = fn(): i32 {
        let x = 5;
        return x;
    };
    print(f());
    print(" ");
    print(x);
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "5 100", "stdout: {:?}", stdout);
}

#[test]
fn captura_em_laco() {
    // Todas as iterações capturam a MESMA célula do contador (semântica de
    // upvalue por variável, não por iteração).
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn main(): Unit {
    let i = 0;
    let ultimo = 0;
    while i < 3 {
        let f = fn(): i32 { return i; };
        ultimo = f();
        i = i + 1;
    }
    print("ultimo=" + ultimo);
    print(" i=" + i);
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "ultimo=2 i=3", "stdout: {:?}", stdout);
}

#[test]
fn closure_como_argumento_com_captura() {
    // Closure capturando variável local passa como argumento e é chamada
    // múltiplas vezes pelo receptor.
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn aplica_dupla(f: fn(i32): i32, x: i32): i32 {
    return f(f(x));
}
fn main(): Unit {
    let base = 10;
    let f = fn(x: i32): i32 { return x + base; };
    print(aplica_dupla(f, 5));
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "25", "stdout: {:?}", stdout);
}

#[test]
fn nativo_contador_funciona() {
    // v0.22.0: o backend nativo gera closures — contador compartilhado
    // (células no heap) executando de verdade no binário.
    let fonte = r#"
package t;
fn main(): Unit {
    let n = 0;
    let inc = fn(): i32 { n = n + 1; return n; };
    let le = fn(): i32 { return n; };
    print(inc());
    print(" ");
    print(inc());
    print(" ");
    print(le());
    print("\n");
}
"#;
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let arquivo = std::env::temp_dir().join(format!(
        "fib_closures_nat_{}_{}.fib",
        std::process::id(),
        n
    ));
    let mut f = std::fs::File::create(&arquivo).expect("criar arquivo");
    f.write_all(fonte.as_bytes()).expect("escrever fonte");
    let bin = arquivo.with_extension("bin");
    let build = Command::new(binario_fib())
        .args(["build-native"])
        .arg(&arquivo)
        .arg("-o")
        .arg(&bin)
        .arg("-t")
        .arg("x86_64-macos")
        .arg("--no-cache")
        .output()
        .expect("executar build-native");
    assert!(
        build.status.success(),
        "build-native deveria passar: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let exec = Command::new(&bin).output().expect("executar binário");
    let _ = std::fs::remove_file(&arquivo);
    let _ = std::fs::remove_file(&bin);
    assert!(exec.status.success());
    let stdout = String::from_utf8_lossy(&exec.stdout).to_string();
    assert_eq!(stdout.trim(), "1 2 2", "stdout: {:?}", stdout);
}

#[test]
fn closure_float() {
    // Closure com parâmetros/retorno float (xmm na chamada indireta).
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn main(): Unit {
    let dob = fn(x: f64): f64 { return x * 2.0; };
    print(dob(21.5));
    print("\n");
    let soma = fn(a: f64, b: f64): f64 { return a + b; };
    print(soma(1.5, 2.25));
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert!(stdout.contains("43"), "stdout: {:?}", stdout);
    assert!(stdout.contains("3.75"), "stdout: {:?}", stdout);
}

#[test]
fn closure_dentro_de_corrotina() {
    // Closure criada e chamada dentro de `async fn` (pilha de corrotina).
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
async fn tarefa(): i32 {
    let mult = fn(x: i32): i32 { return x * 3; };
    return mult(14);
}
fn main(): Unit {
    let f = tarefa();
    let r = await f;
    print("r=" + r);
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "r=42", "stdout: {:?}", stdout);
}

#[test]
fn cache_incremental_com_closure() {
    // Round-trip da serialização de AST com lambda (tag 24 do cache):
    // a segunda execução (com cache) produz a mesma saída.
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "fib_closures_cache_{}_{}",
        std::process::id(),
        n
    ));
    std::fs::create_dir_all(&dir).expect("criar diretório");
    let fonte = dir.join("main.fib");
    std::fs::write(
        &fonte,
        b"package t;\nfn main(): Unit {\n    let n = 0;\n    let inc = fn(): i32 { n = n + 1; return n; };\n    print(inc());\n    print(inc());\n    print(\"\\n\");\n}\n",
    )
    .expect("escrever fonte");
    let mut saidas = Vec::new();
    for _ in 0..2 {
        let s = Command::new(binario_fib())
            .arg("run")
            .arg(&fonte)
            .current_dir(&dir)
            .output()
            .expect("executar fib run");
        saidas.push(String::from_utf8_lossy(&s.stdout).to_string());
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(saidas[0], saidas[1], "cache alterou a saída");
    assert_eq!(saidas[0].trim(), "12", "stdout: {:?}", saidas[0]);
}
