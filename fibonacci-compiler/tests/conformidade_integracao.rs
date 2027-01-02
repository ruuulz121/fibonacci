//! Testes de conformidade: VM vs Backend Nativo.
//!
//! Cada teste executa o mesmo programa-fonte:
//! 1. Na VM (`fib run`)
//! 2. No backend nativo (`fib build-native` + execução do binário compilado)
//! e compara **stdout e código de saída** — não basta compilar.
//!
//! Objetivo: garantir que VM e nativo sejam a mesma linguagem sob a mesma
//! sintaxe, com comportamento observável idêntico.
//!
//! Recursos compartilhados (suportados pelos dois backends):
//!   - Funções, parâmetros, retorno
//!   - Variáveis locais
//!   - If / else if / else
//!   - While, loop, break, continue
//!   - Operadores aritméticos, comparação, lógica
//!   - Concatenação de strings (texto+texto e texto+número/bool/nulo)
//!   - `match` (literal inteiro, curinga `_`, identificador)
//!   - Arrays (`[...]`, `arr[i]`) e structs (criação + acesso a campos)
//!   - `try/handle` com captura real (divisão por zero, índice fora dos
//!     limites, `?` em nulo) e operador `?`
//!   - Módulos multi-arquivo (`import`, `from ... import`, constantes `pub`)
//!   - Paralelismo real: `spawn`/`join` com isolates (threads) e canais
//!     compartilhados (v0.24.0 no nativo; o identificador de isolate nunca
//!     é impresso — só o resultado de `join`)

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static CONTADOR: AtomicU64 = AtomicU64::new(0);

fn binario_fib() -> &'static str {
    env!("CARGO_BIN_EXE_fib")
}

/// Target nativo para a plataforma atual.
fn target_nativo() -> &'static str {
    if cfg!(target_os = "macos") {
        "x86_64-macos"
    } else if cfg!(target_os = "linux") {
        "x86_64-linux"
    } else if cfg!(target_os = "windows") {
        "x86_64-windows"
    } else {
        "x86_64-linux"
    }
}

/// Verifica se um arquivo Mach-O tem cabeçalho válido (magic number).
fn cabecalho_macho_valido(caminho: &std::path::Path) -> bool {
    let dados = match std::fs::read(caminho) {
        Ok(d) => d,
        Err(_) => return false,
    };
    if dados.len() < 4 {
        return false;
    }
    // MH_MAGIC_64 = 0xfeedfacf (little-endian: cf fa ed fe)
    &dados[0..4] == [0xcf, 0xfa, 0xed, 0xfe]
}

/// Executa o fonte na VM e no nativo, retornando ambos os resultados.
fn executar_fonte(codigo: &str) -> ConformidadeResultado {
    let n = CONTADOR.fetch_add(1, Ordering::SeqCst);
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let arquivo = std::env::temp_dir().join(format!(
        "fib_conformidade_{}_{}_{}.fib",
        std::process::id(),
        n,
        timestamp
    ));
    let mut f = std::fs::File::create(&arquivo).expect("criar arquivo");
    f.write_all(codigo.as_bytes()).expect("escrever fonte");
    // Binário nativo gravado no diretório de trabalho (permite execução no macOS)
    let saida_native = std::env::current_dir()
        .unwrap_or_else(|_| std::env::temp_dir())
        .join(format!(
            "fib_conformidade_native_{}_{}_{}",
            std::process::id(),
            n,
            timestamp
        ));

    // 1) Executa na VM
    let vm = Command::new(binario_fib())
        .arg("run")
        .arg(&arquivo)
        .output()
        .expect("executar fib run (VM)");

    // 2) Compila e executa no nativo
    let compile = Command::new(binario_fib())
        .arg("build-native")
        .arg(&arquivo)
        .arg("-o")
        .arg(&saida_native)
        .arg("-t")
        .arg(target_nativo())
        .output()
        .expect("executar fib build-native");

    let compilacao_stderr = String::from_utf8_lossy(&compile.stderr).to_string();

    // 3) Executa o binário nativo de verdade e captura stdout/stderr/código.
    let nativo_exec = if compile.status.success() {
        let _ = std::fs::set_permissions(&saida_native, std::fs::Permissions::from_mode(0o755));
        match Command::new(&saida_native).output() {
            Ok(out) => Some(out),
            Err(e) => {
                eprintln!("Não foi possível executar o binário nativo: {}", e);
                None
            }
        }
    } else {
        None
    };

    let (nativo_stdout, nativo_stderr, nativo_code, nativo_executou) = match &nativo_exec {
        Some(out) => (
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
            out.status.code(),
            true,
        ),
        None => (String::new(), String::new(), None, false),
    };
    let cabecalho_valido = cabecalho_macho_valido(&saida_native);

    let _ = std::fs::remove_file(&arquivo);
    let _ = std::fs::remove_file(&saida_native);
    let _ = std::fs::remove_file(saida_native.with_extension("fibcache"));

    ConformidadeResultado {
        vm_ok: vm.status.success(),
        nativo_ok: cabecalho_valido,
        nativo_executou,
        vm_stdout: String::from_utf8_lossy(&vm.stdout).to_string(),
        nativo_stdout,
        vm_stderr: String::from_utf8_lossy(&vm.stderr).to_string(),
        nativo_stderr,
        compilacao_stderr,
        vm_code: vm.status.code(),
        nativo_code,
        nativo_compilou: compile.status.success(),
    }
}

struct ConformidadeResultado {
    vm_ok: bool,
    nativo_ok: bool,
    nativo_executou: bool,
    vm_stdout: String,
    nativo_stdout: String,
    vm_stderr: String,
    nativo_stderr: String,
    compilacao_stderr: String,
    vm_code: Option<i32>,
    nativo_code: Option<i32>,
    nativo_compilou: bool,
}

macro_rules! teste_conformidade {
    ($nome:ident, $codigo:expr) => {
        #[test]
        fn $nome() {
            let r = executar_fonte($codigo);
            // A VM deve sempre executar com sucesso
            assert!(
                r.vm_ok,
                "VM falhou ao executar.\
VM stderr: {}\
VM code: {:?}",
                r.vm_stderr, r.vm_code
            );
            // O nativo deve compilar e produzir um binário válido
            assert!(
                r.nativo_compilou,
                "Compilação nativa falhou.\
stderr: {}",
                r.compilacao_stderr
            );
            assert!(
                r.nativo_ok,
                "Binário nativo não tem cabeçalho válido."
            );
            // O binário nativo deve EXECUTAR de verdade: sem isso a
            // conformidade é cega a divergências de runtime.
            assert!(
                r.nativo_executou,
                "Binário nativo compilou mas não executou.\
stderr: {}",
                r.nativo_stderr
            );
            // Comparação estrita de stdout e código de saída.
            assert_eq!(
                r.vm_stdout,
                r.nativo_stdout,
                "Divergência de stdout entre VM e nativo.\
VM: {:?}\
Nativo: {:?}\
VM stderr: {:?}\
Nativo stderr: {:?}",
                r.vm_stdout, r.nativo_stdout, r.vm_stderr, r.nativo_stderr
            );
            assert_eq!(
                r.vm_code,
                r.nativo_code,
                "Divergência de código de saída entre VM e nativo.\
VM: {:?}\
Nativo: {:?}",
                r.vm_code, r.nativo_code
            );
        }
    };
}

/// Conformidade estrita para programas que TERMINAM COM ERRO: VM e nativo
/// devem falhar (código de saída ≠ 0), com o MESMO stdout e o MESMO código
/// de saída. Usada para erros não capturados (unwinding entre frames).
macro_rules! teste_conformidade_erro {
    ($nome:ident, $codigo:expr) => {
        #[test]
        fn $nome() {
            let r = executar_fonte($codigo);
            assert!(!r.vm_ok, "VM deveria falhar (exit code: {:?})", r.vm_code);
            assert!(
                r.nativo_compilou,
                "Compilação nativa falhou. stderr: {}",
                r.compilacao_stderr
            );
            assert!(r.nativo_executou, "Nativo deveria executar e falhar.");
            assert_eq!(
                r.vm_stdout, r.nativo_stdout,
                "Divergência de stdout.\nVM: {:?}\nNativo: {:?}",
                r.vm_stdout, r.nativo_stdout
            );
            assert_eq!(
                r.vm_code, r.nativo_code,
                "Divergência de código de saída.\nVM: {:?}\nNativo: {:?}",
                r.vm_code, r.nativo_code
            );
            assert_ne!(r.vm_code, Some(0));
        }
    };
}

/// Testes de recursos ainda não gerados no backend nativo: a VM deve executar
/// corretamente e o compilador nativo deve falhar com diagnóstico claro
/// (nunca silenciosamente ou com panic).
macro_rules! teste_vm_com_nativo_nao_suportado {
    ($nome:ident, $codigo:expr) => {
        #[test]
        fn $nome() {
            let r = executar_fonte($codigo);
            assert!(
                r.vm_ok,
                "VM falhou ao executar.\
VM stderr: {}\
VM code: {:?}",
                r.vm_stderr, r.vm_code
            );
            assert!(
                !r.nativo_compilou,
                "Nativo compilou recurso ainda não suportado (atualize o teste para conformidade estrita)."
            );
            assert!(
                r.compilacao_stderr.starts_with("Erro: ")
                    && (r.compilacao_stderr.contains("não suportada")
                        || r.compilacao_stderr.contains("não suportado")
                        || r.compilacao_stderr.contains("não declarada")),
                "Erro nativo deve ser diagnóstico claro, encontrado: {:?}",
                r.compilacao_stderr
            );
        }
    };
}

// ===== Funções =====

teste_conformidade!(
    funcao_soma_retorno,
    r#"
package t;
fn soma(a: i32, b: i32): i32 {
    return a + b;
}
fn main(): Unit {
    print(soma(2, 3));
    print("\n");
}
"#
);

// ===== If / else if / else =====

teste_conformidade!(
    if_encadeado,
    r#"
package t;
fn main(): Unit {
    let x = 2;
    if x == 1 {
        print("um\n");
    } else if x == 2 {
        print("dois\n");
    } else {
        print("outro\n");
    }
}
"#
);

// ===== While com break e continue =====

teste_conformidade!(
    while_break_continue,
    r#"
package t;
fn main(): Unit {
    let i = 0;
    let s = 0;
    while i < 10 {
        i = i + 1;
        if i % 2 == 0 {
            continue;
        }
        if i > 7 {
            break;
        }
        s = s + i;
    }
    print(s);
    print("\n");
}
"#
);

// ===== Loop infinito com break =====

teste_conformidade!(
    loop_break,
    r#"
package t;
fn main(): Unit {
    let j = 0;
    loop {
        j = j + 1;
        if j == 5 {
            break;
        }
        print(j);
    }
    print("\n");
}
"#
);

// ===== Concatenação de strings =====

teste_conformidade!(
    concat_strings,
    r#"
package t;
fn saudacao(nome: string): string {
    return "Olá, " + nome + "!";
}
fn main(): Unit {
    print(saudacao("mundo"));
    print("\n");
    print("valor fixo: ");
    print(42);
    print("\n");
}
"#
);

// Nota: variáveis globais não são suportadas pelo backend nativo (v0.9.1),
// portanto não estão na suíte de conformidade ainda.

// ===== Múltiplas funções e chamadas =====

teste_conformidade!(
    chamada_encadeada,
    r#"
package t;
fn dobro(x: i32): i32 {
    return x * 2;
}
fn quadruplo(x: i32): i32 {
    return dobro(dobro(x));
}
fn main(): Unit {
    print(quadruplo(3));
    print("\n");
}
"#
);

// ===== Aritmética com floats =====

teste_conformidade!(
    aritmetica_float,
    r#"
package t;
fn main(): Unit {
    print(0.1 + 0.2);
    print("\n");
    print(3.14 + 2.0);
    print("\n");
}
"#
);

teste_conformidade!(
    concatenacao_texto_numero,
    r#"
package t;
fn main(): Unit {
    print("v=" + 7);
    print("\n");
    print(1 + " unidade");
    print("\n");
    print("neg=" + -5);
    print("\n");
    print("b=" + true);
    print("\n");
    print("z=" + 0);
    print("\n");
}
"#
);

teste_conformidade!(
    concatenacao_texto_float,
    r#"
package t;
fn main(): Unit {
    print("x=" + (0.1 + 0.2));
    print("\n");
    print("y=" + (3.14 + 2.0));
    print("\n");
    print("z=" + 2.0);
    print("\n");
    print("w=" + -2.5);
    print("\n");
    print("t=" + (1.0 / 3.0));
    print("\n");
}
"#
);

// ===== Match =====

teste_conformidade!(
    match_literal_e_curinga,
    r#"
package t;
fn main(): Unit {
    let x = 2;
    match x {
        1 => print("um\n"),
        2 => print("dois\n"),
        3 => print("tres\n"),
        _ => print("outro\n"),
    }
    match 1 {
        1 => print("A\n"),
        _ => print("B\n"),
    }
}
"#
);

teste_conformidade!(
    match_sem_correspondencia,
    r#"
package t;
fn main(): Unit {
    let x = 9;
    match x {
        1 => print("um\n"),
        2 => print("dois\n"),
    }
    print("fim\n");
}
"#
);

// ===== Structs =====

teste_conformidade!(
    struct_criacao_e_acesso,
    r#"
package t;
struct Ponto { x: i32, y: i32 };
fn main(): Unit {
    let p = Ponto { x: 10, y: 20 };
    print(p.x);
    print("\n");
    print(p.y);
    print("\n");
}
"#
);

// ===== Arrays =====

teste_conformidade!(
    array_criacao_e_acesso,
    r#"
package t;
fn main(): Unit {
    let arr = [1, 2, 3];
    print(arr[0]);
    print("\n");
    print(arr[1]);
    print("\n");
    print(arr[2]);
    print("\n");
}
"#
);

teste_conformidade!(
    array_tamanho_e_empurrar,
    r#"
package t;
fn main(): Unit {
    let a = [1, 2, 3];
    print(array_tamanho(a));
    print(",");
    let b = array_empurrar(a, 4);
    print(array_tamanho(a));
    print(",");
    print(array_tamanho(b));
    print(",");
    print(b[3]);
    print("\n");
}
"#
);

teste_conformidade!(
    struct_e_array_como_parametro_e_retorno,
    r#"
package t;
struct Ponto { x: i32, y: i32 };
fn soma_x(p: Ponto): i32 {
    return p.x + p.y;
}
fn cria(a: i32, b: i32): Ponto {
    return Ponto { x: a, y: b };
}
fn pares(): Vec<i32> {
    return [1, 2, 3];
}
fn tam(arr: Vec<i32>): i32 {
    return array_tamanho(arr);
}
fn main(): Unit {
    print(soma_x(cria(3, 4)));
    print("\n");
    print(tam(pares()));
    print("\n");
    print(tam([7, 8, 9, 10]));
    print("\n");
}
"#
);

teste_conformidade!(
    traits_e_impl_dispatch,
    r#"
package t;
trait Area {
    fn calcular_area(self): i32;
}
struct Quadrado { lado: i32 };
impl Area for Quadrado {
    fn calcular_area(self): i32 {
        return self.lado * self.lado;
    }
}
struct Retangulo { largura: i32, altura: i32 };
impl Area for Retangulo {
    fn calcular_area(self): i32 {
        return self.largura * self.altura;
    }
}
struct Ponto { x: i32, y: i32 };
impl Ponto {
    fn deslocar(self, dx: i32, dy: i32): i32 {
        return self.x + dx + self.y + dy;
    }
}
fn main(): Unit {
    let q = Quadrado { lado: 5 };
    print(q.calcular_area());
    print("\n");
    let r = Retangulo { largura: 3, altura: 4 };
    print(r.calcular_area());
    print("\n");
    let p = Ponto { x: 1, y: 2 };
    print(p.deslocar(3, 4));
    print("\n");
}
"#
);

// ===== try/handle =====

teste_conformidade!(
    try_handle_captura_erro,
    r#"
package t;
fn main(): Unit {
    try {
        print(10 / 0);
    } handle e => {
        print("erro: ");
        print(e);
        print("\n");
    }
    print("depois do try\n");
}
"#
);

teste_conformidade!(
    try_sem_erro,
    r#"
package t;
fn main(): Unit {
    try {
        print("ok\n");
    } handle e => {
        print("erro: ");
        print(e);
        print("\n");
    }
    print("depois do try\n");
}
"#
);

teste_conformidade!(
    try_captura_oob_e_interrogacao,
    r#"
package t;
fn main(): Unit {
    try {
        let a = [1, 2, 3];
        print(a[10]);
    } handle e => {
        print("oob: ");
        print(e);
        print("\n");
    }
    try {
        let x = null;
        let y = x?;
        print(y);
    } handle e => {
        print("nulo: ");
        print(e);
        print("\n");
    }
    try {
        try {
            print(1 % 0);
        } handle e => {
            print("interno: ");
            print(e);
            print("\n");
        }
    } handle e => {
        print("externo: ");
        print(e);
        print("\n");
    }
    print("fim\n");
}
"#
);

// ===== Canais CSP =====

teste_conformidade!(
    canal_envio_recebimento,
    r#"
package t;
fn main(): Unit {
    let c = canal_novo();
    send(c, 42);
    let v = recv(c);
    print(v);
    print("\n");
}
"#
);

teste_conformidade!(
    dormir_pausa_execucao,
    r#"
package t;
fn main(): Unit {
    print("antes\n");
    dormir(120);
    print("depois\n");
}
"#
);

// time::agora(): o valor absoluto difere entre execuções (relógio), então a
// conformidade usa invariantes determinísticos: valor positivo, monotonia
// entre duas chamadas e grandeza de milissegundos-epoch (> 1e12 = pós-2001,
// o que descobre confusão com segundos). Primeiro built-in com namespace —
// exercita `time::agora` → tabela "time.agora" de ponta a ponta.
teste_conformidade!(
    time_agora_invariantes,
    r#"
package t;
fn main(): Unit {
    let a = time::agora();
    let b = time::agora();
    print("pos=" + (a > 0) + "\n");
    print("mono=" + (b >= a) + "\n");
    print("grandeza=" + (a > 1000000000000) + "\n");
}
"#
);

// ===== captura de erros ENTRE frames (unwinding, v0.20.0) =====

teste_conformidade!(
    captura_erro_entre_frames,
    r#"
package t;
fn divide(a: i32, b: i32): i32 {
    return a / b;
}
fn nivel2(): i32 { return divide(1, 0); }
fn nivel1(): i32 { return nivel2(); }
fn main(): Unit {
    try {
        print(nivel1());
    } handle e => {
        print("capturado: " + e + "\n");
    }
    print("depois\n");
}
"#
);

teste_conformidade!(
    handler_mais_proximo_captura,
    r#"
package t;
fn explode(): i32 { return 1 / 0; }
fn fundo(): i32 { return explode(); }
fn meio(): i32 {
    try {
        print(fundo());
    } handle e => {
        print("meio pegou: " + e + "\n");
    }
    return -1;
}
fn main(): Unit {
    print(meio());
    print("\nfim\n");
}
"#
);

teste_conformidade!(
    try_com_retorno_dentro,
    r#"
package t;
fn f(): i32 {
    try {
        return 42;
    } handle e => {
        return -1;
    }
}
fn main(): Unit {
    print("f=" + f() + "\n");
}
"#
);

teste_conformidade!(
    corrotina_captura_interna,
    r#"
package t;
async fn tarefa(): i32 {
    try {
        let x = 1 / 0;
        return x;
    } handle e => {
        return -1;
    }
}
fn main(): Unit {
    let f = tarefa();
    let r = await f;
    print("r=" + r + "\n");
}
"#
);

teste_conformidade_erro!(
    erro_nao_capturado_encerra,
    r#"
package t;
fn explode(): i32 { return 1 / 0; }
fn main(): Unit {
    print("antes\n");
    print(explode());
}
"#
);

// ===== closures (v0.21.0 na VM; v0.22.0 nos dois backends) =====

teste_conformidade!(
    closure_contador_compartilhado,
    r#"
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
"#
);

teste_conformidade!(
    closure_fabrica_sobrevive_ao_frame,
    r#"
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
"#
);

teste_conformidade!(
    closure_ordem_superior,
    r#"
package t;
fn aplica(f: fn(i32): i32, x: i32): i32 {
    return f(x);
}
fn main(): Unit {
    print(aplica(fn(x: i32): i32 { return x * 3; }, 14));
    print("\n");
}
"#
);

teste_conformidade!(
    closure_aninhada_com_reexporte,
    r#"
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
"#
);

teste_conformidade!(
    closure_erro_capturado,
    r#"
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
"#
);

teste_conformidade!(
    closure_float,
    r#"
package t;
fn main(): Unit {
    let dob = fn(x: f64): f64 { return x * 2.0; };
    print(dob(21.5));
    print("\n");
    let soma = fn(a: f64, b: f64): f64 { return a + b; };
    print(soma(1.5, 2.25));
    print("\n");
}
"#
);

// Regressão do bug histórico do `while` nativo (condição compilada uma vez
// antes do label do loop — laço com condição mutável girava para sempre;
// descoberto pelos testes de closure em laço, v0.22.0).
teste_conformidade!(
    while_condicao_mutavel,
    r#"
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
"#
);

teste_conformidade_erro!(
    corrotina_erro_nao_capturado,
    r#"
package t;
async fn tarefa(): i32 { return 1 / 0; }
fn main(): Unit {
    print("antes\n");
    let f = tarefa();
    let r = await f;
    print(r);
}
"#
);

teste_conformidade!(
    canal_produtor_consumidor,
    r#"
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
"#
);

// ===== Async/Await =====

teste_conformidade!(
    async_await_basico,
    r#"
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
"#
);

teste_conformidade!(
    async_multiplas,
    r#"
package t;
async fn soma(a: i32, b: i32): i32 {
    return a + b;
}
async fn dobro(x: i32): i32 {
    return x * 2;
}
fn main(): Unit {
    let r1 = await soma(10, 20);
    print(r1);
    print("\n");
    let r2 = await dobro(r1);
    print(r2);
    print("\n");
}
"#
);

// ===== Paralelismo real: spawn/join (v0.24.0) =====
//
// Os isolates rodam em threads nos dois backends (VM: thread + instância
// própria de VM; nativo: clone/pthread). O identificador devolvido por
// `spawn` nunca é impresso (VM: id sequencial; nativo: ponteiro do
// contexto) — só o resultado de `join(h)`, que desde a v0.25.0 é tipado
// (herda o tipo de retorno do alvo quando o handle é rastreado). Desde a
// v0.26.0 corrotinas rodam DENTRO de isolates (escalonador próprio por
// isolate — no nativo, estado por bloco em r15).

teste_conformidade!(
    spawn_join_escalar,
    r#"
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
"#
);

teste_conformidade!(
    canal_entre_isolates,
    r#"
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
"#
);

teste_conformidade!(
    erro_de_isolate_capturado,
    r#"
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
"#
);

teste_conformidade!(
    spawn_aninhado,
    r#"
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
"#
);

teste_conformidade!(
    spawn_multiplo_resultados,
    r#"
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
"#
);

// ===== Join tipado (v0.25.0) =====
//
// `let h = spawn f(...)` rastreja o handle: `join(h)` devolve o resultado
// com o tipo de retorno de `f` nos dois backends — aritmética e impressão
// com o tipo certo (bool/char/float/string inclusive).

teste_conformidade!(
    join_bool,
    r#"
package t;
fn ok(): bool { return true; }
fn main(): Unit {
    let h = spawn ok();
    print(join(h));
    print("\n");
}
"#
);

teste_conformidade!(
    join_char,
    r#"
package t;
fn letra(): char { return 'x'; }
fn main(): Unit {
    let h = spawn letra();
    print(join(h));
    print("\n");
}
"#
);

teste_conformidade!(
    join_float,
    r#"
package t;
fn media(): f64 { return 2.5; }
fn main(): Unit {
    let h = spawn media();
    print(join(h));
    print("\n");
}
"#
);

teste_conformidade!(
    join_texto,
    r#"
package t;
fn sauda(): string { return "olá"; }
fn main(): Unit {
    let h = spawn sauda();
    print(join(h));
    print("\n");
}
"#
);

teste_conformidade!(
    join_aritmetica,
    r#"
package t;
fn base(): i32 { return 20; }
fn main(): Unit {
    let h = spawn base();
    let r = join(h) + 22;
    print(r);
    print("\n");
}
"#
);

// ===== Corrotinas dentro de isolates (v0.26.0) =====
//
// Cada isolate tem o PRÓPRIO escalonador (no nativo, estado por bloco
// apontado por r15 — filas/futuros/contextos não são compartilhados com o
// main). Corrotinas fire-and-forget são drenadas antes do isolate concluir.

teste_conformidade!(
    corrotina_dentro_de_isolate,
    r#"
package t;
async fn tarefa(x: i32): i32 { return x * 2; }
fn worker(n: i32): i32 {
    let f = tarefa(n);
    return await f;
}
fn main(): Unit {
    let h = spawn worker(21);
    print(join(h));
    print("\n");
}
"#
);

teste_conformidade!(
    corrotina_fire_and_forget_isolate,
    r#"
package t;
async fn avisa() {
    print("aviso do isolate\n");
}
fn worker(): i32 {
    let f = avisa();
    return 7;
}
fn main(): Unit {
    let h = spawn worker();
    print(join(h));
    print("\n");
}
"#
);

teste_conformidade!(
    corrotina_isolate_multipla,
    r#"
package t;
async fn um(): i32 { return 1; }
async fn dois(x: i32): i32 { return x + 1; }
fn worker(): i32 {
    let a = um();
    let b = dois(41);
    let r1 = await a;
    let r2 = await b;
    return r1 + r2;
}
fn main(): Unit {
    let h = spawn worker();
    print(join(h));
    print("\n");
}
"#
);

// ===== Closures completas (v0.27.0) =====
//
// Chamada imediata `(fn(){...})()`, por índice `fs[0]()`, campo de struct
// (`let c = p.f; c()`) e RECURSÃO via closure (tipo de retorno anotado)
// funcionam nos dois backends — a captura por célula (compartilhada) já
// existia desde a v0.21.0/v0.22.0.

teste_conformidade!(
    closure_imediata,
    r#"
package t;
fn main(): Unit {
    let r = (fn(): i32 { return 1; })();
    print(r);
    print("\n");
}
"#
);

teste_conformidade!(
    closure_indice,
    r#"
package t;
fn main(): Unit {
    let fs = [fn(): i32 { return 41; }, fn(): i32 { return 1; }];
    let r = fs[0]() + fs[1]();
    print(r);
    print("\n");
}
"#
);

teste_conformidade!(
    closure_campo,
    r#"
package t;
struct Par { f: fn(): i32 };
fn main(): Unit {
    let p = Par{ f: fn(): i32 { return 7; } };
    let c = p.f;
    print(c());
    print("\n");
}
"#
);

teste_conformidade!(
    closure_recursiva,
    r#"
package t;
fn main(): Unit {
    let f = fn(n: i32): i32 {
        if n <= 0 { return 0; }
        return f(n - 1) + 1;
    };
    print(f(5));
    print("\n");
}
"#
);

teste_conformidade!(
    closure_recursiva_captura,
    r#"
package t;
fn main(): Unit {
    let base = 10;
    let f = fn(n: i32): i32 {
        if n <= 0 { return 0; }
        return f(n - 1) + base;
    };
    print(f(3));
    print("\n");
}
"#
);

// ===== Inferência + campo closure + spawn de closures (v0.28.0) =====

teste_conformidade!(
    closure_inferida_int,
    r#"
package t;
fn main(): Unit {
    let f = fn(x: i32) { return x + 1; };
    print(f(1));
    print("\n");
}
"#
);

teste_conformidade!(
    closure_inferida_bool,
    r#"
package t;
fn main(): Unit {
    let f = fn(x: i32) { return x > 0; };
    print(f(1));
    print("\n");
}
"#
);

teste_conformidade!(
    closure_inferida_float,
    r#"
package t;
fn main(): Unit {
    let f = fn(x: f64) { return x * 2.5; };
    print(f(2.0));
    print("\n");
}
"#
);

teste_conformidade!(
    closure_recursiva_inferida,
    r#"
package t;
fn main(): Unit {
    let f = fn(n: i32) {
        if n <= 0 { return 0; }
        return f(n - 1) + 1;
    };
    print(f(5));
    print("\n");
}
"#
);

teste_conformidade!(
    closure_metodo_campo,
    r#"
package t;
struct Par { f: fn(): i32 };
fn main(): Unit {
    let p = Par{ f: fn(): i32 { return 7; } };
    print(p.f());
    print("\n");
}
"#
);

teste_conformidade!(
    closure_atravessa_spawn,
    r#"
package t;
fn worker(f: fn(): i32): i32 {
    return f();
}
fn main(): Unit {
    let f = fn(): i32 { return 41; };
    let h = spawn worker(f);
    print(join(h) + 1);
    print("\n");
}
"#
);

// ===== Closures async (v0.29.0) =====
//
// `async fn(...)` como expressão: a chamada cria corrotina + futuro (o
// `await` desempacota), como numa `async fn` nomeada. VM: dispatch em
// runtime no ChamarFechamento; nativo: rastreamento estático (VarLocal).

teste_conformidade!(
    closure_async_await,
    r#"
package t;
fn main(): Unit {
    let f = async fn(x: i32): i32 { return x * 2; };
    let r = await f(21);
    print(r);
    print("\n");
}
"#
);

teste_conformidade!(
    closure_async_fire_and_forget,
    r#"
package t;
fn main(): Unit {
    let f = async fn() { print("aviso\n"); };
    f();
    print("fim\n");
}
"#
);

teste_conformidade!(
    closure_async_captura,
    r#"
package t;
fn main(): Unit {
    let mult = 3;
    let f = async fn(x: i32): i32 { return x * mult; };
    print(await f(4));
    print("\n");
}
"#
);

teste_conformidade!(
    closure_async_inferida,
    r#"
package t;
fn main(): Unit {
    let f = async fn(x: i32) { return x > 0; };
    print(await f(1));
    print("\n");
    print(await f(-1));
    print("\n");
}
"#
);

teste_conformidade!(
    closure_async_corrotina,
    r#"
package t;
async fn externa(q: i32): i32 {
    let f = async fn(x: i32): i32 { return x * 3; };
    return await f(q);
}
fn main(): Unit {
    print(await externa(5));
    print("\n");
}
"#
);

teste_conformidade!(
    closure_async_multipla,
    r#"
package t;
fn main(): Unit {
    let f = async fn(x: i32): i32 { return x + 1; };
    print(await f(1));
    print("\n");
    print(await f(2));
    print("\n");
}
"#
);

// ===== Paralelismo real do pool (v0.30.0) =====
//
// Corrotinas de nível main rodam num pool (worker 0 = a própria main thread
// + workers extras). O escalonamento nativo é não-determinístico (a ordem
// em que os workers concluem tarefas varia), então os testes abaixo usam
// apenas padrões DETERMINÍSTICOS: somas independentes de ordem, cadeias de
// dependência (await aninhado) e recv cujos valores somam o mesmo em
// qualquer ordem. A VM continua cooperativa (determinística) — o contraste
// é proposital: mesmo stdout nos dois backends.

teste_conformidade!(
    paralelo_pool_soma,
    r#"
package t;
async fn parcela(n: i64): i64 {
    let acc = 0;
    let i = 0;
    while i < n {
        acc = acc + i * 3;
        i = i + 1;
    }
    return acc;
}
fn main(): Unit {
    let a = parcela(200000);
    let b = parcela(200000);
    let c = parcela(200000);
    let d = parcela(200000);
    let r = await a + await b + await c + await d;
    print(r);
    print("\n");
}
"#
);

teste_conformidade!(
    paralelo_pool_await_encadeado,
    r#"
package t;
async fn nivel1(x: i32): i32 {
    return x + 1;
}
async fn nivel2(x: i32): i32 {
    let y = await nivel1(x);
    return y * 10;
}
async fn nivel3(x: i32): i32 {
    let y = await nivel2(x);
    return y + 5;
}
fn main(): Unit {
    let r = await nivel3(4);
    print(r);
    print("\n");
}
"#
);

// Produtor ÚNICO: a ordem dos envios é fixa e o canal é FIFO — o stdout
// é determinístico mesmo com o produtor correndo num worker (ou na própria
// main thread, consoante o agendamento). Cobre o caminho recv-da-main com
// produtor em corotina (rendezvous/WAKE entre threads).
teste_conformidade!(
    paralelo_pool_canal_ordem,
    r#"
package t;
async fn produtor(c: Chan<i32>): Unit {
    send(c, 1);
    send(c, 4);
    send(c, 9);
    send(c, 16);
    send(c, 25);
}
fn main(): Unit {
    let c = canal_novo();
    let p = produtor(c);
    let v1 = recv(c);
    print(v1);
    print("\n");
    let v2 = recv(c);
    print(v2);
    print("\n");
    let v3 = recv(c);
    print(v3);
    print("\n");
    let v4 = recv(c);
    print(v4);
    print("\n");
    let v5 = recv(c);
    print(v5);
    print("\n");
    let fim = await p;
}
"#
);

teste_conformidade!(
    paralelo_pool_estresse,
    r#"
package t;
async fn tarefa(id: i32): i32 {
    return id * id;
}
fn main(): Unit {
    let f1 = tarefa(1);
    let f2 = tarefa(2);
    let f3 = tarefa(3);
    let f4 = tarefa(4);
    let f5 = tarefa(5);
    let f6 = tarefa(6);
    let f7 = tarefa(7);
    let f8 = tarefa(8);
    let f9 = tarefa(9);
    let f10 = tarefa(10);
    let f11 = tarefa(11);
    let f12 = tarefa(12);
    let f13 = tarefa(13);
    let f14 = tarefa(14);
    let f15 = tarefa(15);
    let f16 = tarefa(16);
    let s = await f1 + await f2 + await f3 + await f4;
    let s2 = await f5 + await f6 + await f7 + await f8;
    let s3 = await f9 + await f10 + await f11 + await f12;
    let s4 = await f13 + await f14 + await f15 + await f16;
    print(s + s2 + s3 + s4);
    print("\n");
}
"#
);
