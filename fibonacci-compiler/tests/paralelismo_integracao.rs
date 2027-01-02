//! Testes de integração do paralelismo real (v0.23.0 na VM, v0.24.0 no
//! nativo): `spawn`/`join` com isolates.
//!
//! **Escopo**: VM (`fib run`) + backend nativo (v0.24.0: isolate = thread
//! do SO — `clone` no ELF / `pthread_create` no Mach-O — com pilha própria;
//! canais compartilhados com spinlock global). O nativo tem limitações
//! documentadas (alvo/retorno escalares ou Unit, sem corrotina dentro de
//! isolate, handle = ponteiro do contexto — nunca impresso em testes) — os
//! testes `nativo_*` cobrem sucesso e erros claros de compilação. A
//! conformidade estrita VM/nativo de spawn/join está em
//! `tests/conformidade_integracao.rs`.
//!
//! Modelo: cada `spawn nome(args)` roda `nome` em um ISOLATE (thread +
//! instância própria de VM, modelo Erlang/Web Workers — sem compartilhamento
//! de memória). Comunicação: canais compartilhados (message passing) ou o
//! resultado em `join(h)`. `join` é determinístico (espera o isolate);
//! interleaving entre isolates NÃO é determinístico — os testes forçam
//! ordem via join/rendezvous de canal.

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
        "fib_paralelismo_{}_{}_{}.fib",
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
        .arg("--no-cache")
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
fn spawn_join_escalar() {
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn dobra(x: i32): i32 {
    return x * 2;
}
fn main(): Unit {
    let h = spawn dobra(21);
    let r = join(h);
    print(r);
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "42", "stdout: {:?}", stdout);
}

#[test]
fn spawn_join_com_texto() {
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn sauda(nome: string): string {
    return "olá, " + nome;
}
fn main(): Unit {
    let h = spawn sauda("mundo");
    print(join(h));
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "olá, mundo", "stdout: {:?}", stdout);
}

#[test]
fn canal_entre_isolates() {
    // Canais atravessam a fronteira de isolate (ids do registro
    // compartilhado). O rendezvous/buffer garante a mensagem; os joins
    // determinizam a saída.
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn ping(c: canal) {
    send(c, "ping");
}
fn pong(c: canal) {
    let m = recv(c);
    print("receptor recebeu: " + m);
    print("\n");
}
fn main(): Unit {
    let c = canal_novo();
    let h1 = spawn ping(c);
    let h2 = spawn pong(c);
    join(h1);
    join(h2);
    print("fim\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert!(
        stdout.contains("receptor recebeu: ping"),
        "stdout: {:?}",
        stdout
    );
    assert!(stdout.contains("fim"), "stdout: {:?}", stdout);
    // A mensagem chega antes do "fim" (join ordena).
    let pos_msg = stdout.find("receptor recebeu").unwrap();
    let pos_fim = stdout.find("fim").unwrap();
    assert!(pos_msg < pos_fim, "ordem: {:?}", stdout);
}

#[test]
fn erro_de_isolate_vira_erro_capturavel() {
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn falha() {
    let x = 1 / 0;
}
fn main(): Unit {
    let h = spawn falha();
    try {
        let r = join(h);
        print(r);
    } handle e => {
        print("capturado: " + e + "\n");
    }
    print("fim\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert!(
        stdout.contains("capturado: isolate: Divisão por zero"),
        "stdout: {:?}",
        stdout
    );
    assert!(stdout.contains("fim"), "stdout: {:?}", stdout);
}

#[test]
fn spawn_multiplo_resultados() {
    // Vários isolates em paralelo; join ordena a saída (determinística).
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn soma_ate(n: i32): i32 {
    let acc = 0;
    let i = 0;
    while i < n {
        acc = acc + i;
        i = i + 1;
    }
    return acc;
}
fn main(): Unit {
    let h1 = spawn soma_ate(100);
    let h2 = spawn soma_ate(200);
    let h3 = spawn soma_ate(300);
    print(join(h1));
    print(" ");
    print(join(h2));
    print(" ");
    print(join(h3));
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    // 0+..+99 = 4950; 0+..+199 = 19900; 0+..+299 = 44850.
    assert_eq!(stdout.trim(), "4950 19900 44850", "stdout: {:?}", stdout);
}

#[test]
fn spawn_aninhado() {
    // Isolate que cria seu próprio isolate (paralelismo aninhado).
    let (ok, stdout, stderr) = executar_fonte(r#"
package t;
fn interno(): i32 {
    return 7;
}
fn externo(): i32 {
    let h = spawn interno();
    return join(h);
}
fn main(): Unit {
    let h = spawn externo();
    print(join(h));
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "7", "stdout: {:?}", stdout);
}

#[test]
fn spawn_rejeita_argumento_nao_portavel() {
    // Closure como argumento: pertence ao isolate de origem (células
    // compartilhadas não atravessam threads) — erro claro.
    let (ok, _stdout, stderr) = executar_fonte(r#"
package t;
fn worker(f: fn(): i32): i32 {
    return f();
}
fn main(): Unit {
    let f = fn(): i32 { return 1; };
    let h = spawn worker(f);
    print(join(h));
}
"#);
    assert!(!ok, "deveria falhar");
    let tudo = format!("{}", stderr);
    assert!(
        tudo.contains("não portável"),
        "erro claro esperado, obtido: {}",
        tudo
    );
}

#[test]
fn join_de_identificador_invalido() {
    let (ok, _stdout, stderr) = executar_fonte(r#"
package t;
fn main(): Unit {
    let h = join(999);
    print(h);
}
"#);
    assert!(!ok, "deveria falhar");
    assert!(stderr.contains("join"), "stderr: {}", stderr);
}

#[test]
fn cache_incremental_com_spawn() {
    // Round-trip da serialização de AST com Spawn (tag 25 do cache):
    // a segunda execução (com cache) produz a mesma saída.
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "fib_paralelismo_cache_{}_{}",
        std::process::id(),
        n
    ));
    std::fs::create_dir_all(&dir).expect("criar diretório");
    let fonte = dir.join("main.fib");
    std::fs::write(
        &fonte,
        b"package t;\nfn dobra(x: i32): i32 {\n    return x * 2;\n}\nfn main(): Unit {\n    let h = spawn dobra(21);\n    print(join(h));\n    print(\"\\n\");\n}\n",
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
    assert_eq!(saidas[0].trim(), "42", "stdout: {:?}", saidas[0]);
}

/// Compila `codigo` para o alvo nativo do host e, se compilar, executa o
/// binário. Devolve `(sucesso, stdout, stderr)` — quando a compilação falha,
/// stdout/stderr trazem a saída do compilador.
fn executar_nativo(codigo: &str) -> (bool, String, String) {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let arquivo = std::env::temp_dir().join(format!(
        "fib_paralelismo_nat_{}_{}.fib",
        std::process::id(),
        n
    ));
    let mut f = std::fs::File::create(&arquivo).expect("criar arquivo");
    f.write_all(codigo.as_bytes()).expect("escrever fonte");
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
    if !build.status.success() {
        let _ = std::fs::remove_file(&arquivo);
        return (
            false,
            String::from_utf8_lossy(&build.stdout).to_string(),
            String::from_utf8_lossy(&build.stderr).to_string(),
        );
    }
    let run = Command::new(&bin).output().expect("executar binário nativo");
    let _ = std::fs::remove_file(&arquivo);
    let _ = std::fs::remove_file(&bin);
    (
        run.status.success(),
        String::from_utf8_lossy(&run.stdout).to_string(),
        String::from_utf8_lossy(&run.stderr).to_string(),
    )
}

#[test]
fn nativo_spawn_join_executa() {
    // v0.24.0: o backend nativo roda isolates (threads) com spawn/join.
    let (ok, stdout, stderr) = executar_nativo(r#"
package t;
fn dobra(x: i32): i32 {
    return x * 2;
}
fn main(): Unit {
    let h = spawn dobra(21);
    let r = join(h);
    print(r);
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "42", "stdout: {:?}", stdout);
}

#[test]
fn nativo_canal_entre_isolates_executa() {
    // Canais atravessam isolates no nativo (buffer compartilhado sob
    // spinlock; recv em polling). Os joins determinizam a saída.
    let (ok, stdout, stderr) = executar_nativo(r#"
package t;
fn ping(c: Chan<i32>) {
    send(c, 7);
}
fn pong(c: Chan<i32>) {
    let m = recv(c);
    print("receptor recebeu: ");
    print(m);
    print("\n");
}
fn main(): Unit {
    let c = canal_novo();
    let h1 = spawn ping(c);
    let h2 = spawn pong(c);
    join(h1);
    join(h2);
    print("fim\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert!(
        stdout.contains("receptor recebeu: 7"),
        "stdout: {:?}",
        stdout
    );
    assert!(stdout.contains("fim"), "stdout: {:?}", stdout);
    let pos_msg = stdout.find("receptor recebeu").unwrap();
    let pos_fim = stdout.find("fim").unwrap();
    assert!(pos_msg < pos_fim, "ordem: {:?}", stdout);
}

#[test]
fn nativo_spawn_retorno_float_executa() {
    // v0.25.0: join tipado — retorno flutuante do alvo executa (o join
    // herda o tipo de retorno do alvo; impressão igual à VM).
    let (ok, stdout, stderr) = executar_nativo(r#"
package t;
fn media(): f64 { return 1.5; }
fn main(): Unit {
    let h = spawn media();
    print(join(h));
    print("\n");
}
"#);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "1.5", "stdout: {:?}", stdout);
}

#[test]
fn nativo_spawn_retorno_struct_da_erro() {
    // Struct como retorno: o join não teria como imprimir com o tipo
    // concreto — erro de compilação claro (nunca divergência silenciosa).
    let (ok, stdout, stderr) = executar_nativo(r#"
package t;
struct Ponto { x: i32, y: i32 };
fn par(): Ponto { return Ponto{x: 1, y: 2}; }
fn main(): Unit {
    let h = spawn par();
    print(join(h));
}
"#);
    assert!(!ok, "build deveria falhar");
    let tudo = format!("{}{}", stdout, stderr);
    assert!(
        tudo.contains("spawn") && tudo.contains("retorno"),
        "erro claro esperado, obtido: {}",
        tudo
    );
}

#[test]
fn nativo_spawn_closure_da_erro() {
    // Closure não é portável para isolate (células compartilhadas não
    // atravessam threads) — erro claro, mesma política da VM.
    let (ok, stdout, stderr) = executar_nativo(r#"
package t;
fn worker(f: fn(): i32): i32 {
    return f();
}
fn main(): Unit {
    let f = fn(): i32 { return 1; };
    let h = spawn worker(f);
    print(join(h));
}
"#);
    assert!(!ok, "build deveria falhar");
    let tudo = format!("{}{}", stdout, stderr);
    assert!(
        tudo.contains("não portável"),
        "erro claro esperado, obtido: {}",
        tudo
    );
}
