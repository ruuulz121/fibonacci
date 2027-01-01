//! Testes de integração da Fase 2: built-ins `fs::ler_arquivo`,
//! `fs::escrever_arquivo` e `fs::existe`.
//!
//! **Escopo**: VM (`fib run`). O backend nativo ainda não implementa os
//! built-ins `fs::*` — recebe erro de compilação claro apontando para a VM
//! (teste `natvo_fs_da_erro_clare` abaixo verifica isso). Por isso não há
//! conformidade estrita VM/nativo para estes built-ins (ver
//! `documentacao/13-status-funcionalidades.md`).
//!
//! Semântica (definida na Fase 2, divergindo da spec planejada antiga que
//! usava `Result`): falhas de I/O são **erros de execução** — capturáveis
//! com `try/handle` — e `fs::existe` nunca falha (qualquer erro vira
//! `false`).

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
        "fib_fs{}_{}_{}.fib",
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

/// Caminho único de teste em temp_dir (o programa fib escreve/lê nele).
fn caminho_unico(suffix: &str) -> String {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir()
        .join(format!(
            "fib_fs_dado_{}_{}_{}.txt",
            std::process::id(),
            n,
            suffix
        ))
        .to_string_lossy()
        .to_string()
}

#[test]
fn escrever_ler_round_trip() {
    let caminho = caminho_unico("rt");
    let fonte = format!(
        r#"package t;
fn main(): Unit {{
    fs::escrever_arquivo("{c}", "olá, fs\n");
    let conteudo = fs::ler_arquivo("{c}");
    print("lido=" + conteudo);
}}
"#,
        c = caminho
    );
    let (ok, stdout, stderr) = executar_fonte(&fonte);
    let _ = std::fs::remove_file(&caminho);
    assert!(ok, "stderr: {}", stderr);
    assert!(stdout.contains("lido=olá, fs\n"), "stdout: {:?}", stdout);
}

#[test]
fn escrever_sobrescreve() {
    let caminho = caminho_unico("sw");
    let fonte = format!(
        r#"package t;
fn main(): Unit {{
    fs::escrever_arquivo("{c}", "primeiro");
    fs::escrever_arquivo("{c}", "segundo");
    print(fs::ler_arquivo("{c}"));
}}
"#,
        c = caminho
    );
    let (ok, stdout, stderr) = executar_fonte(&fonte);
    let _ = std::fs::remove_file(&caminho);
    assert!(ok, "stderr: {}", stderr);
    assert_eq!(stdout.trim(), "segundo", "stdout: {:?}", stdout);
}

#[test]
fn existe_verdadeiro_e_falso() {
    let caminho = caminho_unico("ex");
    let inexistente = format!("{}.nao_existe", caminho);
    let fonte = format!(
        r#"package t;
fn main(): Unit {{
    print("antes=" + fs::existe("{c}") + "\n");
    fs::escrever_arquivo("{c}", "x");
    print("depois=" + fs::existe("{c}") + "\n");
    print("inexistente=" + fs::existe("{i}") + "\n");
}}
"#,
        c = caminho,
        i = inexistente
    );
    let (ok, stdout, stderr) = executar_fonte(&fonte);
    let _ = std::fs::remove_file(&caminho);
    assert!(ok, "stderr: {}", stderr);
    assert!(stdout.contains("antes=false"), "stdout: {:?}", stdout);
    assert!(stdout.contains("depois=true"), "stdout: {:?}", stdout);
    assert!(stdout.contains("inexistente=false"), "stdout: {:?}", stdout);
}

#[test]
fn ler_inexistente_vira_erro_de_execucao() {
    let inexistente = caminho_unico("inexistente");
    let fonte = format!(
        r#"package t;
fn main(): Unit {{
    print(fs::ler_arquivo("{c}"));
}}
"#,
        c = inexistente
    );
    let (ok, _stdout, stderr) = executar_fonte(&fonte);
    assert!(!ok, "deveria falhar");
    assert!(
        stderr.contains("fs::ler_arquivo"),
        "stderr: {}",
        stderr
    );
}

#[test]
fn try_handle_captura_falha_de_leitura() {
    let inexistente = caminho_unico("captura");
    let fonte = format!(
        r#"package t;
fn main(): Unit {{
    try {{
        print(fs::ler_arquivo("{c}"));
    }} handle e => {{
        print("capturado: ");
        print(e);
        print("\n");
    }}
    print("depois\n");
}}
"#,
        c = inexistente
    );
    let (ok, stdout, stderr) = executar_fonte(&fonte);
    assert!(ok, "stderr: {}", stderr);
    assert!(
        stdout.contains("capturado: fs::ler_arquivo"),
        "stdout: {:?}",
        stdout
    );
    assert!(stdout.contains("depois"), "stdout: {:?}", stdout);
}

#[test]
fn escrever_em_diretorio_inexistente_vira_erro() {
    let caminho = format!("{}subdir_q_nao_existe/arquivo.txt", caminho_unico("dir"));
    let fonte = format!(
        r#"package t;
fn main(): Unit {{
    fs::escrever_arquivo("{c}", "x");
}}
"#,
        c = caminho
    );
    let (ok, _stdout, stderr) = executar_fonte(&fonte);
    assert!(!ok, "deveria falhar");
    assert!(
        stderr.contains("fs::escrever_arquivo"),
        "stderr: {}",
        stderr
    );
}

#[test]
fn nativo_fs_da_erro_clare() {
    // O backend nativo não implementa fs::*: erro de compilação claro
    // apontando para a VM (em vez de "função não declarada").
    let fonte = r#"package t;
fn main(): Unit {
    print(fs::existe("/tmp"));
}
"#;
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let arquivo = std::env::temp_dir().join(format!(
        "fib_fs_nat_{}_{}.fib",
        std::process::id(),
        n
    ));
    let mut f = std::fs::File::create(&arquivo).expect("criar arquivo");
    f.write_all(fonte.as_bytes()).expect("escrever fonte");
    let saida = Command::new(binario_fib())
        .args(["build-native"])
        .arg(&arquivo)
        .arg("-o")
        .arg(arquivo.with_extension("bin"))
        .arg("-t")
        .arg("x86_64-macos")
        .arg("--no-cache")
        .output()
        .expect("executar build-native");
    let _ = std::fs::remove_file(&arquivo);
    let _ = std::fs::remove_file(arquivo.with_extension("bin"));
    assert!(!saida.status.success(), "build deveria falhar");
    let stderr = String::from_utf8_lossy(&saida.stderr).to_string();
    let stdout = String::from_utf8_lossy(&saida.stdout).to_string();
    let tudo = format!("{}{}", stdout, stderr);
    assert!(
        tudo.contains("fs.existe") && tudo.contains("VM"),
        "erro claro esperado, obtido: {}",
        tudo
    );
}
