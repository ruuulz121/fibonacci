# fibonacci

Linguagem de programação fibonacci e seu compilador `fib` (versão **0.5.6**), escritos em Rust usando apenas a biblioteca padrão (`std`).

## Recursos

- **VM de bytecode**: `fib run arquivo.fib` — executa em qualquer plataforma com Rust.
- **Compilação nativa AOT**: `fib build-native arquivo.fib -o programa [-t <alvo>]`
  - `x86_64-linux` — ELF64 (estático sem FFI; dinâmico com `libc.so.6` se houver `extern "C"`)
  - `x86_64-macos` — Mach-O (link fraco com libSystem via `dyld`)
  - `x86_64-windows` — PE32+ (importando `kernel32.dll`/`ucrtbase`)
- **FFI C real** (`extern "C"`): tipos primitivos, strings C, ponteiros e funções variádicas.
  - Na VM (`fib run`): resolução de símbolos via `dlopen`/`dlsym`.
  - No nativo (`fib build-native`): símbolos resolvidos pelo carregador dinâmico de cada SO.
- **Entrada do usuário**: `ler_linha(): string` lê uma linha do stdin (v0.5.5).
- **Laços de repetição**: `while` e `loop` com saltos relativos (v0.5.6).
- **Ferramentas**: `fib run`, `fib build`, `fib build-native`, `fib test`, `fib fmt`, `fib new`, `fib add`, `fib install`.

## Estrutura

- `fibonacci-compiler/` — código-fonte do compilador, exemplos e testes (`cargo test`).
- `documentacao/` — documentação da linguagem (introdução, guia, referência técnica, receitas, FAQ e changelog).
- `fibonacci-compiler/exemplos/` — exemplos funcionais de FFI C.

## Construir e executar

```bash
# 1. Clonar o repositório
git clone https://github.com/ruuulz121/fibonacci.git
cd fibonacci

# 2. Compilar o compilador (o crate fica em fibonacci-compiler/)
cd fibonacci-compiler
cargo build --release

# 3. Executar o exemplo de FFI C na VM
./target/release/fib run exemplos/ffi_c.fib

# 4. Compilar nativo para Linux x86_64
./target/release/fib build-native exemplos/ffi_c.fib -o programa --target x86_64-linux

# Compilar para macOS ou Windows
./target/release/fib build-native exemplos/ffi_c.fib -o programa --target x86_64-macos
./target/release/fib build-native exemplos/ffi_c.fib -o programa.exe --target x86_64-windows
```

Saída esperada de `fib run exemplos/ffi_c.fib`:

```
Ola do C via FFI!
17
42
printf: 20 + 22 = 42
```

Consulte `documentacao/01-introducao.md` e `fibonacci-compiler/FERRAMENTAS.md` para detalhes, limitações e uso da CLI.

## Changelog resumido

- **v0.5.6** — Laços de repetição `while` e `loop` com saltos relativos de 16 bits.
- **v0.5.5** — Built-in `ler_linha(): string` para entrada do usuário (stdin).
- **v0.5.4** — Compilação nativa multi-plataforma: ELF64 Linux, Mach-O macOS, PE32+ Windows, sem ferramentas externas.
- **v0.5.3** — FFI C real (`extern "C"` sem `unsafe`): VM via `dlopen`/`dlsym`, nativo com ELF64 dinâmico/PLT/GOT.
- **v0.5.0** — Compilador nativo AOT x86_64, GC mark-and-sweep, strings e ponto flutuante no código nativo.

## Limitações conhecidas da v0.5.4

- Este repositório foi desenvolvido e validado apenas em **macOS x86_64**. Não é possível confirmar que os binários nativos gerados (ELF Linux, Mach-O macOS, PE Windows) executam corretamente em outras plataformas; teste no alvo de destino antes de usar em produção.
- Binários nativos gerados em uma plataforma não rodam em outra; execute `fib run` para portabilidade ou compile no alvo desejado.
- VM: sem mistura de argumentos inteiros/ponteiros e flutuantes na mesma chamada FFI.
- Nativo: sem argumentos na pilha, sem `argc`/`argv`, sem `struct`/`enum`/arrays/globais.
