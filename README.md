# fibonacci

Linguagem de programação fibonacci e seu compilador `fib` (versão **0.7.6**), escritos em Rust usando apenas a biblioteca padrão (`std`).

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

- **v0.7.6** — `try/handle` com captura de erros em runtime implementada, 29 testes passando.
- **v0.7.5** — Formatação de floats corrigida, 26 testes passando, match totalmente funcional.
- **v0.7.4** — Formatação limpa de floats corrigida (`0.30000000000000004` → `0.3`), 26 testes passando.
- **v0.7.3** — `match` funcional (pattern matching com literais e curinga), `try/handle` para tratamento de erros.
- **v0.7.2** — Arrays/structs: `array_empurrar` retorna tipo correto; testes paralelos estáveis (contador atômico).
- **v0.7.1** — Builds pré-compilados do compilador para Linux (musl estático), macOS e Windows (PE32+); shim dlopen no Windows.
- **v0.7.0** — Ponto flutuante robusto na VM: promoção automática int/float, formatação limpa, 6 testes de integração; backend nativo macOS Mach-O experimental.
- **v0.6.0** — Arrays `[...]` com indexação, structs com campos, `match` com padrões, `string_para_inteiro`, `inteiro_para_string`, `array_empurrar`, `array_tamanho`.
- **v0.5.7** — Documentação de SemVer (MAJOR.MINOR.PATCH) e lista de recursos não implementados.
- **v0.5.6** — Laços de repetição `while` e `loop` com saltos relativos de 16 bits.
- **v0.5.5** — Built-in `ler_linha(): string` para entrada do usuário (stdin).
- **v0.5.4** — Compilação nativa multi-plataforma: ELF64 Linux, Mach-O macOS, PE32+ Windows, sem ferramentas externas.
- **v0.5.3** — FFI C real (`extern "C"` sem `unsafe`): VM via `dlopen`/`dlsym`, nativo com ELF64 dinâmico/PLT/GOT.
- **v0.5.0** — Compilador nativo AOT x86_64, GC mark-and-sweep, strings e ponto flutuante no código nativo.

## Versionamento (SemVer)

O projeto segue [Semantic Versioning](https://semver.org/): `MAJOR.MINOR.PATCH`

| Tipo | Exemplo | Quando usar |
|------|---------|-------------|
| **MAJOR** | `0.5.6` → `1.0.0` | Mudança que quebra compatibilidade (remove recursos, muda sintaxe) |
| **MINOR** | `0.5.6` → `0.6.0` | Adiciona recurso novo sem quebrar nada (ex: `while`, `ler_linha`) |
| **PATCH** | `0.5.6` → `0.5.7` | Apenas correção de bugs ou documentação (ex: consertar divisão por zero) |

## Recursos não implementados (planejados)

Os seguintes itens estão registrados no código mas **não têm implementação funcional**:

- **Arrays** (`[...]`): opcodes `CriarArray` / `Índice` estão definidos mas não implementados.
- **Structs**: opcodes `CriarEstrutura` / `AcessoCampo` estão definidos mas não implementados.
- **`match`**: apenas esqueleto (faz `Pop`, sem desvio de ramos).
- **`io::ler_linha()`**: entrada do usuário não implementada (apenas `ler_linha()` built-in global existe).
- **`string_para_inteiro` / `inteiro_para_string`**: registradas como nativas mas sem corpo.
- **`array_empurrar`**: registrado como nativo mas sem corpo.

## Limitações conhecidas da v0.5.6

- Este repositório foi desenvolvido e validado apenas em **macOS x86_64**. Não é possível confirmar que os binários nativos gerados (ELF Linux, Mach-O macOS, PE Windows) executam corretamente em outras plataformas; teste no alvo de destino antes de usar em produção.
- Binários nativos gerados em uma plataforma não rodam em outra; execute `fib run` para portabilidade ou compile no alvo desejado.
- VM: sem mistura de argumentos inteiros/ponteiros e flutuantes na mesma chamada FFI.
- Nativo: sem argumentos na pilha, sem `argc`/`argv`, sem `struct`/`enum`/arrays/globais.
