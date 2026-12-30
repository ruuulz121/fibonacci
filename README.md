# fibonacci

Linguagem de programação fibonacci e seu compilador `fib` (versão **0.5.3**), escritos em Rust usando apenas a biblioteca padrão (`std`).

- **VM de bytecode**: `fib run arquivo.fib`
- **Compilação nativa AOT para Linux x86_64**: `fib build-native arquivo.fib -o programa`
  - programas sem FFI geram ELF64 estático e autocontido (syscalls Linux diretas, sem libc);
  - programas com `extern "C"` geram ELF64 dinâmico linkado a `libc.so.6`.
- **FFI C real** (`extern "C"`): resolução de símbolos via `dlopen`/`dlsym` na VM e via `.dynsym`/`.rela.dyn`/`.got`/`.plt` no binário nativo.
- **Ferramentas**: `fib run`, `fib build`, `fib build-native`, `fib test`, `fib fmt`, `fib new`, `fib add`, `fib install`.

## Estrutura

- `fibonacci-compiler/` — código-fonte do compilador, exemplos e testes (`cargo test`).
- `documentacao/` — documentação da linguagem (introdução, guia, referência técnica, receitas, FAQ e changelog).
- `fibonacci-compiler/exemplos/ffi_c.fib` — exemplo funcional de FFI C.

## Construir e executar

```bash
# 1. Clonar o repositório
git clone https://github.com/ruuulz121/fibonacci.git
cd fibonacci

# 2. Compilar o compilador (o crate fica em fibonacci-compiler/)
cd fibonacci-compiler
cargo build --release

# 3. Executar o exemplo
./target/release/fib run exemplos/ffi_c.fib
```

Consulte `documentacao/01-introducao.md` e `fibonacci-compiler/FERRAMENTAS.md` para detalhes, limitações e uso da CLI.

## Limitações conhecidas da v0.5.3

- O compilador nativo emite apenas ELF64 para Linux x86_64; alvos macOS/Windows são rejeitados.
- A FFI nativa cobre apenas `extern "C"` e símbolos de `libc.so.6`, com até 6 argumentos inteiros/ponteiro e 8 flutuantes em registradores.
- A FFI na VM não suporta misturar argumentos inteiros/ponteiro e flutuantes na mesma chamada.
