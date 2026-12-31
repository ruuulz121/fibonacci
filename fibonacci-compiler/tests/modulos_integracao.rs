//! Testes de integração de múltiplos arquivos/módulos (`import`) e
//! compilação incremental (VM, bytecode e backend nativo).
//!
//! Cada teste cria um projeto temporário isolado com `lume.toml`, `src/` e
//! `.fib_cache/`, executando o binário real `fib`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

fn binario_fib() -> &'static str {
    env!("CARGO_BIN_EXE_fib")
}

fn projeto_temporario() -> PathBuf {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("fib_modulos_{}_{}_{}", std::process::id(), n, nanos));
    fs::create_dir_all(dir.join("src")).expect("criar src/");
    fs::write(
        dir.join("lume.toml"),
        "[package]\nnome = \"teste_modulos\"\nversao = \"1.0.0\"\n\n[dependencias]\n",
    )
    .expect("criar lume.toml");
    dir
}

fn escrever(raiz: &Path, relativo: &str, codigo: &str) {
    let caminho = raiz.join(relativo);
    if let Some(pai) = caminho.parent() {
        fs::create_dir_all(pai).expect("criar diretório do módulo");
    }
    fs::write(caminho, codigo).expect("escrever módulo");
}

fn executar(args: &[&str]) -> Output {
    Command::new(binario_fib())
        .args(args)
        .output()
        .expect("executar fib")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn target_nativo() -> &'static str {
    if cfg!(target_os = "macos") {
        "x86_64-macos"
    } else if cfg!(target_os = "linux") {
        "x86_64-linux"
    } else {
        "x86_64-windows"
    }
}

#[test]
fn import_simples_e_namespace() {
    let dir = projeto_temporario();
    escrever(&dir, "src/util.fib", r#"
package teste_modulos;
pub fn soma(a: i32, b: i32): i32 { return a + b; }
fn secreto(): i32 { return 99; }
"#);
    escrever(&dir, "src/main.fib", r#"
package teste_modulos;
import util;
fn main(): Unit {
    print(soma(1, 2));
    print("\n");
    print(util::soma(10, 20));
    print("\n");
    print(util.soma(3, 4));
    print("\n");
}
"#);
    let saida = executar(&["run", dir.join("src/main.fib").to_str().unwrap()]);
    assert!(saida.status.success(), "VM falhou: {}", stderr(&saida));
    assert_eq!(stdout(&saida).trim(), "3\n30\n7");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn import_com_alias_nao_expõe_simbolos_qualificados() {
    let dir = projeto_temporario();
    escrever(&dir, "src/util.fib", r#"
package teste_modulos;
pub fn dobro(x: i32): i32 { return x * 2; }
"#);
    escrever(&dir, "src/main.fib", r#"
package teste_modulos;
import util as u;
fn main(): Unit {
    print(u::dobro(21));
    print("\n");
}
"#);
    let saida = executar(&["run", dir.join("src/main.fib").to_str().unwrap()]);
    assert!(saida.status.success(), "VM falhou: {}", stderr(&saida));
    assert_eq!(stdout(&saida).trim(), "42");

    // `import util as u;` não deve disponibilizar `dobro` sem qualificação.
    escrever(&dir, "src/main.fib", r#"
package teste_modulos;
import util as u;
fn main(): Unit { print(dobro(2)); }
"#);
    let saida2 = executar(&["run", "--no-cache", dir.join("src/main.fib").to_str().unwrap()]);
    assert!(!saida2.status.success(), "nome não qualificado deveria falhar");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn from_import_com_alias_e_constante_literal() {
    let dir = projeto_temporario();
    escrever(&dir, "src/util.fib", r#"
package teste_modulos;
pub const LIMITE: i32 = 7;
pub fn soma(a: i32, b: i32): i32 { return a + b; }
"#);
    escrever(&dir, "src/main.fib", r#"
package teste_modulos;
from util import { soma as somar, LIMITE };
fn main(): Unit {
    print(somar(3, 4));
    print("\n");
    print(LIMITE);
    print("\n");
}
"#);
    let saida = executar(&["run", dir.join("src/main.fib").to_str().unwrap()]);
    assert!(saida.status.success(), "VM falhou: {}", stderr(&saida));
    assert_eq!(stdout(&saida).trim(), "7\n7");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn imports_aninhados_e_diretorios() {
    let dir = projeto_temporario();
    escrever(&dir, "src/lib/helpers.fib", r#"
package teste_modulos;
pub fn triplo(x: i32): i32 { return x * 3; }
"#);
    escrever(&dir, "src/geom.fib", r#"
package teste_modulos;
import lib.helpers;
pub fn area(lado: i32): i32 { return helpers::triplo(lado); }
"#);
    escrever(&dir, "src/main.fib", r#"
package teste_modulos;
import geom;
fn main(): Unit {
    print(geom::area(5));
    print("\n");
}
"#);
    let saida = executar(&["run", dir.join("src/main.fib").to_str().unwrap()]);
    assert!(saida.status.success(), "VM falhou: {}", stderr(&saida));
    assert_eq!(stdout(&saida).trim(), "15");

    // Também aceita caminho entre aspas.
    escrever(&dir, "src/main.fib", r#"
package teste_modulos;
import "lib/helpers.fib";
fn main(): Unit { print(triplo(4)); }
"#);
    let saida2 = executar(&["run", dir.join("src/main.fib").to_str().unwrap()]);
    assert!(saida2.status.success(), "VM falhou: {}", stderr(&saida2));
    assert_eq!(stdout(&saida2).trim(), "12");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ciclo_de_importacao_e_detectado() {
    let dir = projeto_temporario();
    escrever(&dir, "src/a.fib", "package t;\nimport b;\npub fn fa(): i32 { return 1; }\n");
    escrever(&dir, "src/b.fib", "package t;\nimport a;\npub fn fb(): i32 { return 2; }\n");
    let saida = executar(&["run", dir.join("src/a.fib").to_str().unwrap()]);
    assert!(!saida.status.success());
    assert!(stderr(&saida).contains("ciclo de importação detectado"), "{}", stderr(&saida));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn modulo_inexistente_e_simbolo_privado_sao_erros_claros() {
    let dir = projeto_temporario();
    escrever(&dir, "src/util.fib", "package t;\nfn secreto(): i32 { return 1; }\n");
    escrever(&dir, "src/main.fib", "package t;\nimport nao_existe;\nfn main(): Unit {}\n");
    let saida = executar(&["run", dir.join("src/main.fib").to_str().unwrap()]);
    assert!(!saida.status.success());
    assert!(stderr(&saida).contains("módulo não encontrado"), "{}", stderr(&saida));

    escrever(&dir, "src/main.fib", "package t;\nfrom util import { secreto };\nfn main(): Unit {}\n");
    let saida2 = executar(&["run", dir.join("src/main.fib").to_str().unwrap()]);
    assert!(!saida2.status.success());
    assert!(stderr(&saida2).contains("não é público"), "{}", stderr(&saida2));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn conflito_de_simbolos_entre_imports_e_reportado() {
    let dir = projeto_temporario();
    escrever(&dir, "src/a.fib", "package t;\npub fn soma(): i32 { return 1; }\n");
    escrever(&dir, "src/b.fib", "package t;\npub fn soma(): i32 { return 2; }\n");
    escrever(&dir, "src/main.fib", r#"
package t;
import a;
import b;
fn main(): Unit { print(soma()); }
"#);
    let saida = executar(&["run", dir.join("src/main.fib").to_str().unwrap()]);
    assert!(!saida.status.success());
    assert!(stderr(&saida).contains("conflito de símbolo"), "{}", stderr(&saida));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cache_incremental_reprocessa_apenas_dependentes() {
    let dir = projeto_temporario();
    escrever(&dir, "src/util.fib", "package t;\npub fn f(): i32 { return 10; }\n");
    escrever(&dir, "src/outro.fib", "package t;\npub fn g(): i32 { return 20; }\n");
    escrever(&dir, "src/main.fib", r#"
package t;
import util;
import outro;
fn main(): Unit {
    print(f() + g());
    print("\n");
}
"#);
    let entry = dir.join("src/main.fib");
    let entrada = entry.to_str().unwrap();
    let saida_out = dir.join("prog.fibc");
    let out = saida_out.to_str().unwrap();

    // 1ª compilação: todos os 3 módulos processados.
    let c1 = executar(&["build", entrada, "-o", out]);
    assert!(c1.status.success(), "{}", stderr(&c1));
    assert!(stdout(&c1).contains("3 recompilado(s), 0 em cache"), "{}", stdout(&c1));

    // 2ª compilação: cache de AST + reutilização do artefato.
    let c2 = executar(&["build", entrada, "-o", out]);
    assert!(c2.status.success(), "{}", stderr(&c2));
    assert!(stdout(&c2).contains("artefato reutilizado"), "{}", stdout(&c2));

    // Altera apenas `util.fib`: `util` e `main` são reprocessados,
    // `outro.fib` permanece em cache.
    escrever(&dir, "src/util.fib", "package t;\npub fn f(): i32 { return 11; }\n");
    let c3 = executar(&["build", entrada, "-o", out]);
    assert!(c3.status.success(), "{}", stderr(&c3));
    assert!(stdout(&c3).contains("2 recompilado(s), 1 em cache"), "{}", stdout(&c3));

    let run = executar(&["run", entrada]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(stdout(&run).trim(), "31");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn build_nativo_multi_arquivo_e_conformidade_com_vm() {
    let dir = projeto_temporario();
    escrever(&dir, "src/calc.fib", r#"
package t;
pub const FATOR: i32 = 3;
pub fn soma(a: i32, b: i32): i32 { return a + b; }
pub fn escalar(x: i32): i32 { return x * FATOR; }
"#);
    escrever(&dir, "src/main.fib", r#"
package t;
import calc as c;
from calc import { soma as somar };
fn main(): Unit {
    print(somar(2, 3));
    print("\n");
    print(c::escalar(7));
    print("\n");
}
"#);
    let entrada = dir.join("src/main.fib");
    let saida = dir.join("programa_nativo");

    let vm = executar(&["run", entrada.to_str().unwrap()]);
    assert!(vm.status.success(), "{}", stderr(&vm));
    assert_eq!(stdout(&vm).trim(), "5\n21");

    let nat = executar(&[
        "build-native", entrada.to_str().unwrap(),
        "-o", saida.to_str().unwrap(),
        "-t", target_nativo(),
    ]);
    assert!(nat.status.success(), "{}", stderr(&nat));
    assert!(saida.exists());
    if cfg!(target_os = "macos") {
        let dados = fs::read(&saida).expect("ler binário");
        assert_eq!(&dados[0..4], &[0xcf, 0xfa, 0xed, 0xfe], "cabeçalho Mach-O inválido");
    }
    let _ = fs::set_permissions(&saida, std::os::unix::fs::PermissionsExt::from_mode(0o755));
    // Conformidade estrita: o binário nativo deve EXECUTAR e produzir o mesmo
    // stdout e código de saída da VM (imports, alias, from-import e constantes).
    let exec = Command::new(&saida).output().expect("executar binário nativo multi-arquivo");
    assert_eq!(
        exec.status.code(),
        vm.status.code(),
        "código de saída divergente entre VM e nativo"
    );
    assert_eq!(
        String::from_utf8_lossy(&exec.stdout),
        stdout(&vm),
        "stdout divergente entre VM e nativo"
    );
    let _ = fs::remove_dir_all(&dir);
}
