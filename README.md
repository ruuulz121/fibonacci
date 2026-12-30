# fibonacci

Linguagem de programação fibonacci e seu compilador `fib` (versão **0.6.0**), escritos em Rust usando apenas a biblioteca padrão (`std`).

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

---

## Programa: sequencia de Fibonacci (`.fib`)

Adicionado a este repositório como exemplo de uso da linguagem.

### Arquivos

| Arquivo | Descrição |
|---------|-----------|
| `fibonacci.fib` | Programa na linguagem Fibonacci: versão iterativa (O(n)), recursiva (didática) e impressão da sequência de F(0) até F(n). |
| `fibonacci.py` | Referência equivalente em Python para comparação e testes rápidos. |
| `README.md` | Este arquivo. |
| `MEMORIAS_FIBONACCI.md` | Memória consolidada de toda a pasta `documentacao/` do repositório. |

### O que o programa `fibonacci.fib` faz

1. Lê uma posição `n` do usuário (`ler_linha()` + `string_para_inteiro()`).
2. Calcula `F(n)` usando a abordagem **iterativa** (O(n)).
3. Imprime toda a sequência de `F(0)` até `F(n)`.
4. Calcula `F(n)` usando a abordagem **recursiva** (O(2^n), didática).

### Exemplo de execução

```
========================================
  SEQUÊNCIA DE FIBONACCI
  Linguagem Fibonacci v0.5.3
========================================

  Digite a posição n: 10

  Resultado (iterativo):
  F(10) = 55

  Sequência de F(0) até F(10):
========================================
  F(0) = 0
  F(1) = 1
  F(2) = 1
  F(3) = 2
  F(4) = 3
  F(5) = 5
  F(6) = 8
  F(7) = 13
  F(8) = 21
  F(9) = 34
  F(10) = 55
========================================

  Resultado (recursivo) de F(10) = 55

========================================
  Fim do programa Fibonacci.
========================================
```

### Funcionalidades da linguagem demonstradas

- `fn` para definição de funções
- `let` / `let mut` para variáveis imutáveis e mutáveis
- Tipos `i64`, `string`, `Unit`
- Estruturas `if / else if / else` e `while`
- Entrada/saída com `print`, `println`, `ler_linha()`, `string_para_inteiro()`
- Recursividade

## Memórias da documentação

Todo o conteúdo da pasta `documentacao/` (introdução, instalação, primeiros passos, guia da linguagem, referência técnica, biblioteca padrão, ferramentas, guias práticos, catálogo de erros, boas práticas, receitas, FAQ/glossário/versões, gráficos) foi consolidado em `MEMORIAS_FIBONACCI.md` e está disponível neste repositório.
