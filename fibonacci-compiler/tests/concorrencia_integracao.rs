//! Testes de integração v0.8.0: captura real de erros (`try/handle`),
//! operador `?`, `break`/`continue`, corrotinas (`async`/`await`) e canais.
//!
//! Cada teste executa um programa-fonte completo com o binário `fib run`.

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
        "fib_concorr_{}_{}_{}.fib",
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

// ===== try/handle com captura real =====

#[test]
fn try_captura_erro_de_indice() {
    let fonte = r#"
package t;
fn main(): Unit {
    try {
        let arr = [1, 2, 3];
        print(arr[10]);
    } handle e => {
        print("capturado: ");
        print(e);
        print("\n");
    }
    print("depois\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert!(
        stdout.contains("capturado: Índice de array fora dos limites"),
        "stdout: {}",
        stdout
    );
    assert!(stdout.contains("depois"), "stdout: {}", stdout);
}

#[test]
fn try_sem_erro_handler_nao_executa() {
    let fonte = r#"
package t;
fn main(): Unit {
    try {
        print("ok\n");
    } handle e => {
        print("handler nao deveria executar\n");
    }
    print("fim\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert!(stdout.contains("ok"), "stdout: {}", stdout);
    assert!(stdout.contains("fim"), "stdout: {}", stdout);
    assert!(
        !stdout.contains("nao deveria"),
        "handler executou sem erro: {}",
        stdout
    );
}

#[test]
fn try_divisao_por_zero_capturada() {
    let fonte = r#"
package t;
fn main(): Unit {
    let x = 0;
    try {
        let y = 10 / x;
        print("nunca: ");
        print(y);
    } handle e => {
        print("erro: ");
        print(e);
        print("\n");
    }
    print("continua\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert!(stdout.contains("erro: "), "stdout: {}", stdout);
    assert!(stdout.contains("continua"), "stdout: {}", stdout);
}

#[test]
fn try_aninhado_handler_interno_captura() {
    let fonte = r#"
package t;
fn main(): Unit {
    try {
        try {
            let arr = [1];
            print(arr[5]);
        } handle e => {
            print("interno\n");
        }
        print("depois do interno\n");
    } handle e => {
        print("externo nao deveria executar\n");
    }
    print("fim\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert!(stdout.contains("interno"), "stdout: {}", stdout);
    assert!(stdout.contains("depois do interno"), "stdout: {}", stdout);
    assert!(stdout.contains("fim"), "stdout: {}", stdout);
    assert!(
        !stdout.contains("externo nao"),
        "handler externo disparou incorretamente: {}",
        stdout
    );
}

#[test]
fn handler_curinga_descarta_mensagem() {
    let fonte = r#"
package t;
fn main(): Unit {
    try {
        let arr = [1];
        print(arr[9]);
    } handle _ => {
        print("curinga\n");
    }
    print("fim\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert!(stdout.contains("curinga"), "stdout: {}", stdout);
    assert!(stdout.contains("fim"), "stdout: {}", stdout);
}

// ===== operador `?` =====

#[test]
fn interrogacao_propaga_nulo_para_handler() {
    let fonte = r#"
package t;
fn main(): Unit {
    try {
        let n = string_para_inteiro("abc")?;
        print("nunca chega: ");
        print(n);
    } handle e => {
        print("erro do ?: ");
        print(e);
        print("\n");
    }
    let m = string_para_inteiro("42")?;
    print("ok: ");
    print(m);
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert!(
        stdout.contains("erro do ?: valor nulo propagado com '?'"),
        "stdout: {}",
        stdout
    );
    assert!(stdout.contains("ok: 42"), "stdout: {}", stdout);
}

#[test]
fn interrogacao_entre_frames() {
    // `?` propaga Null como erro; com unwinding entre frames (v0.20.0) o
    // erro levantado numa função chamada dentro de `try` é capturado pelo
    // handler do frame chamador. VM-only: `string_para_inteiro` não existe
    // no backend nativo (fonte de Null portável hoje).
    let fonte = r#"
package t;
fn talvez(texto: string): i64 {
    let n = string_para_inteiro(texto)?;
    return n;
}
fn main(): Unit {
    try {
        print(talvez("abc"));
        print("nunca chega\n");
    } handle e => {
        print("pegou: ");
        print(e);
        print("\n");
    }
    print("fim\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert!(
        stdout.contains("pegou: valor nulo propagado com '?'"),
        "stdout: {}",
        stdout
    );
    assert!(stdout.contains("fim"), "stdout: {}", stdout);
    assert!(!stdout.contains("nunca chega"), "stdout: {}", stdout);
}

// ===== break / continue =====

#[test]
fn break_interrompe_while() {
    let fonte = r#"
package t;
fn main(): Unit {
    let i = 0;
    while i < 10 {
        i = i + 1;
        if i == 3 {
            break;
        }
        print(i);
    }
    print("|");
    print(i);
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "12|3");
}

#[test]
fn continue_pula_iteracoes() {
    let fonte = r#"
package t;
fn main(): Unit {
    let s = 0;
    let k = 0;
    while k < 10 {
        k = k + 1;
        if k % 2 == 0 {
            continue;
        }
        s = s + k;
    }
    print(s);
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    // 1+3+5+7+9 = 25
    assert_eq!(stdout.trim(), "25");
}

#[test]
fn break_em_loop_infinito() {
    let fonte = r#"
package t;
fn main(): Unit {
    let j = 0;
    loop {
        j = j + 1;
        if j % 2 == 0 {
            continue;
        }
        if j > 5 {
            break;
        }
        print(j);
    }
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "135");
}

// ===== corrotinas async/await =====

#[test]
fn async_await_retorna_valor() {
    let fonte = r#"
package t;
async fn dobra(x: i32): i32 {
    return x * 2;
}
fn main(): Unit {
    let f = dobra(21);
    let r = await f;
    print(r);
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "42");
}

#[test]
fn async_multiplas_corrotinas() {
    let fonte = r#"
package t;
async fn dobra(x: i32): i32 {
    return x * 2;
}
async fn soma(a: i32, b: i32): i32 {
    return a + b;
}
fn main(): Unit {
    let r1 = await dobra(21);
    print(r1);
    print("\n");
    let r2 = await soma(r1, 8);
    print(r2);
    print("\n");
    let r3 = await dobra(5);
    print(r3);
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "42\n50\n10");
}

// ===== canais CSP =====

#[test]
fn canal_simples_enva_e_recebe() {
    let fonte = r#"
package t;
fn main(): Unit {
    let c = canal_novo();
    send(c, 7);
    send(c, 8);
    let a = recv(c);
    let b = recv(c);
    print("a=");
    print(a);
    print(" b=");
    print(b);
    print("\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert_eq!(stdout.trim(), "a=7 b=8");
}

#[test]
fn produtor_consumidor_com_corrotina() {
    let fonte = r#"
package t;
async fn produtor(c: Chan<i32>): Unit {
    send(c, 10);
    send(c, 20);
    send(c, 30);
}
fn main(): Unit {
    let c = canal_novo();
    let p = produtor(c);
    let v1 = recv(c);
    print("v1=");
    print(v1);
    print("\n");
    let v2 = recv(c);
    print("v2=");
    print(v2);
    print("\n");
    let v3 = recv(c);
    print("v3=");
    print(v3);
    print("\n");
    let fim_p = await p;
    print("produtor concluído\n");
}
"#;
    let (ok, stdout, stderr) = executar_fonte(fonte);
    assert!(ok, "falhou: {}", stderr);
    assert!(stdout.contains("v1=10"), "stdout: {}", stdout);
    assert!(stdout.contains("v2=20"), "stdout: {}", stdout);
    assert!(stdout.contains("v3=30"), "stdout: {}", stdout);
    assert!(stdout.contains("produtor concluído"), "stdout: {}", stdout);
}
