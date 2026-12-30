# Ferramentas da linguagem fibonacci

Este documento descreve a **CLI `fib`**, o **formatador `fib fmt`** e o **gerenciador de pacotes** (`lume.toml`).

---

## 1. CLI `fib`

A ferramenta de linha de comando é o ponto de entrada único para desenvolver em fibonacci.

### Sintaxe geral

```
fib <comando> [argumentos] [flags]
```

### Comandos

| Comando | Descrição |
|---------|-----------|
| `fib run <arquivo.fib>` | Executa um programa-fonte diretamente (lex → parse → type-check → bytecode → VM). |
| `fib build <arquivo.fib> [-o <saida>]` | Compila para bytecode `.fibc`. Saída padrão: `<nome>.fibc`. |
| `fib build-native <arquivo.fib> [-o <saida>] [-t <alvo>]` | Compila nativo para ELF64 x86_64 Linux (alvo `x86_64-linux`, padrão). Outros alvos são rejeitados na v0.5.3. |
| `fib test [caminho]` | Executa testes. Se o caminho for um pacote com `lume.toml`, roda todos os arquivos em `testes/*.fib`. |
| `fib fmt [arquivos...] [--check]` | Formata código-fonte. Com `--check`, apenas verifica se está formatado (saída diferente de 0 se não estiver). |
| `fib new <nome> [diretorio]` | Cria um novo projeto com `lume.toml`, `src/main.fib` e pasta `testes/`. |
| `fib add <pacote> [versao]` | Adiciona uma dependência ao `lume.toml` do diretório atual. |
| `fib install [manifesto]` | Instala as dependências declaradas no manifesto (padrão: `lume.toml`). |

### Exemplos

```bash
# Executar um programa simples
fib run src/main.fib

# Compilar para bytecode
fib build src/main.fib -o programa.fibc

# Compilar nativo para Linux x86_64 (único alvo implementado)
fib build-native src/main.fib -o programa --target x86_64-linux

# Rodar testes do pacote atual
fib test

# Formatar todos os arquivos .fib do projeto
fib fmt .

# Verificar formatação sem alterar arquivos (útil em CI)
fib fmt --check src/

# Criar um novo projeto
fib new minha_app ./projetos

# Adicionar dependência
fib add io 1.0
fib add json

# Instalar dependências
fib install
```

---

## 2. Formatador `fib fmt`

Regras de estilo aplicadas automaticamente:

1. **Indentação:** 4 espaços (sem tabs).
2. **Chaves de abertura:** na mesma linha da declaração (`fn main(): Unit {`).
3. **Uma declaração por linha.**
4. **Espaços ao redor de operadores binários:** `a + b`, `x == y`.
5. **Espaço após palavras-chave:** `if`, `else`, `while`, `for`, `fn`.
6. **Não quebra linhas automaticamente** além de 100 caracteres (apenas avisa).

Exemplo de entrada/saída:

```fibonacci
// Antes
if x>0{
print(x);
}

// Depois
if x > 0 {
    print(x);
}
```

Modo de verificação (CI):

```bash
fib fmt --check .
# Retorna 0 se tudo estiver formatado, 1 caso contrário.
```

---

## 3. Gerenciador de pacotes

### Manifesto `lume.toml`

Todo pacote fibonacci possui um manifesto na raiz:

```toml
[package]
nome = "minha_app"
versao = "0.1.0"

[dependencias]
io = "1.0"
json = "*"
```

- `[package].nome`: identificador do pacote (deve coincidir com a declaração `package` em `src/main.fib`).
- `[package].versao`: versão semântica simplificada.
- `[dependencias]`: lista de pacotes e versões desejadas (`*` aceita qualquer).

### Comandos de pacote

```bash
fib add io 1.0        # adiciona ao [dependencias]
fib install           # baixa/liga dependências no registry local
```

### Registry local

Os pacotes instalados são armazenados em:

```
~/.fibonacci/packages/<nome-do-pacote>/
```

Cada pacote instalado contém um marcador `.fibonacci-pkg` com a versão resolvida.

### Fluxo de projeto multi-módulo

1. `fib new calculadora ./projetos` cria a estrutura.
2. Edite `src/calculadora.fib`, `src/validacao.fib`, etc.
3. Em `src/main.fib`, use `import calculadora;` e `import validacao;`.
4. Execute com `fib run src/main.fib` ou `fib test` para a suíte em `testes/`.

---

## 4. Integração com as etapas anteriores

| Etapa | Componente | Status nesta etapa |
|-------|-----------|-------------------|
| 3 | Compilador (`lexer`, `parser`, `type_checker`, `compiler`, `vm`) | Reutilizado pela CLI `fib run` / `fib build` |
| 4 | Testes automatizados (`cargo test`) | Acionados por `fib test` |
| 5 | CLI, formatador, gerenciador de pacotes | Entregue nesta etapa |

---

## 5. Compilação nativa (v0.5.4)

A v0.4 introduziu a compilação AOT (Ahead-of-Time) para x86_64 com montagem
própria de binários, sem `ld`, `as` ou qualquer ferramenta externa. A v0.5.4
expande o suporte para três plataformas e mantém o compilador usando apenas
`std` do Rust.

### Comando `build-native`

```bash
fib build-native <arquivo.fib> [-o <saida>] [-t <alvo>]
```

- `x86_64-linux` — Linux x86_64 (ELF64, estático sem FFI; dinâmico com `libc.so.6` se houver `extern "C"`).
- `x86_64-macos` — macOS x86_64 (Mach-O, link fraco com libSystem via dyld).
- `x86_64-windows` — Windows x86_64 (PE32+, importando `kernel32.dll`/`ucrtbase`).
O padrão é `x86_64-linux` quando `-t`/`--target` não é informado.

```bash
# Programa sem FFI: ELF64 estático e autocontido (sem libc)
fib build-native src/main.fib -o programa

# Programa com FFI C: ELF64 dinâmico linkado a libc.so.6
fib build-native exemplos/ffi_c.fib -o programa_ffi
```

### Dois modos de binário

| Modo | Quando | Características |
|------|--------|-----------------|
| **Linux ELF64 (estático)** | Sem `extern "C"` | 3 `PT_LOAD`, `_start` → `main` → `exit(60)`, syscalls Linux diretas (`write`, `read`, `open`, `close`, `mmap`, `munmap`, `exit`), sem libc. |
| **Linux ELF64 (dinâmico)** | Com `extern "C"` | `PT_INTERP` `/lib64/ld-linux-x86-64.so.2`, `.interp`, `.hash`, `.dynsym`/`.dynstr`, `.rela.dyn` (`R_X86_64_GLOB_DAT`), `.got`, `.plt`, `.dynamic` com `DT_NEEDED libc.so.6`. |
| **macOS Mach-O** | Com ou sem `extern "C"` | Segmentos `__TEXT` e `__DATA`, `LC_UNIXTHREAD` (entry = `main`), `LC_LOAD_DYLINKER` `/usr/lib/dyld`, `LC_LOAD_DYLIB` `libSystem.B.dylib`, símbolos indefinidos resolvidos pelo `dyld`. |
| **Windows PE32+** | Com ou sem `extern "C"` | Cabeçalho DOS + PE, seções `.text`/`.rdata`/`.data`/`.bss`, `ImageBase` `0x140000000`, subsistema CUI, entry point `main`. |

Ambos incluem `.rodata`, `.text`, `.data`, `.bss`, `.symtab`, `.strtab`,
`.shstrtab` e tabela de cabeçalhos de seção. O código é vinculado em
`0x400000`, com segmentos R, RX e RW separados (RW não é executável).

### Exemplo de FFI C (funciona em `fib run` e `fib build-native`)

`exemplos/ffi_c.fib`:

```fibonacci
package ffi_exemplo;

extern "C" {
    fn puts(mensagem: *const u8): i32;
    fn strlen(texto: *const u8): i64;
    fn abs(x: i32): i32;
    fn printf(formato: *const u8, ...): i32;
    fn fflush(stream: *const u8): i32;
}

fn main(): Unit {
    let mensagem = "Ola do C via FFI!";
    puts(mensagem);
    fflush(null);
    println(strlen(mensagem));
    println(abs(-42));
    printf("printf: %d + %d = %d\n", 20, 22, 42);
    fflush(null);
}
```

Saída verificada com `fib run exemplos/ffi_c.fib`:

```
Ola do C via FFI!
17
42
printf: 20 + 22 = 42
```

`fib build-native exemplos/ffi_c.fib -o programa_ffi` gera um ELF64 dinâmico
de aproximadamente 10 KB (validado com `file`, `objdump` e um validador ELF
em Python). `exemplos/ffi_float_nativo.fib` demonstra `printf("%.2f")` com
`f64` no código nativo; ele **não** roda na VM v0.5.3 (veja limitações).

### FFI C real

A declaração `extern "C" { ... }` aceita funções com tipos primitivos
(`i8`..`i64`, `u8`..`u64`, `f32`, `f64`, `bool`, `char`, `string`/`*const u8`),
ponteiros (`*T`, `*const T`, `*mut T`) e `...` no final da lista (ao menos um
parâmetro fixo). Não é necessário `unsafe`.

- **Na VM (`fib run`)**: os símbolos são resolvidos em tempo de execução com
  `dlopen`/`dlsym` na biblioteca C do sistema (libc no Linux, libSystem no
  macOS) e chamados pela ABI da plataforma anfitriã.
- **No nativo (`fib build-native`)**: cada função externa vira um símbolo
  `SHN_UNDEF` em `.dynsym` e um stub de 16 bytes em `.plt`
  (`jmp *slot(%rip)`); o `.rela.dyn` preenche o `.got` via
  `R_X86_64_GLOB_DAT`. O carregador dinâmico do Linux resolve os símbolos em
  `libc.so.6` ao iniciar o processo.
- **Strings**: literais e valores `string` são passados como `const char *`
  (C terminado em NUL). Na VM, retornos `*u8`/`*const u8`/`string` são lidos
  como texto C; no nativo, `*u8`/`*const u8` é impresso como string.

### Limitações conhecidas da v0.5.4

- **Sem execução direta de binários nativos em macOS**: não há
  `docker`, `qemu-x86_64` nem `readelf` neste ambiente. Os binários nativos
  são validados estruturalmente com `file`, `objdump`, `xxd`, parsers de
  Mach-O/PE e harnesses de código x86_64. A execução final de binários
  nativos (Linux ELF, macOS Mach-O ou Windows PE) deve ser feita na
  plataforma correspondente.
- **Apenas `extern "C"` e apenas `libc.so.6` no nativo**: não há linkagem de
  bibliotecas arbitrárias (`libm`, `libsqlite3`, etc.) nem `-l`/`-L`. Funções
  de `libm` (ex.: `pow`, `sqrt`) não estão garantidas no ELF nativo.
- **Nativo — subconjunto da linguagem**: funções, parâmetros/locais escalares
  (inteiros, `f32`/`f64`, `bool`, `char`, `string`, ponteiros FFI), aritmética
  e comparações (inclusive `f64`), lógica, `if/else`, atribuições, `return`,
  chamadas internas, `print`/`println` e FFI. Não são suportados: `struct`,
  `enum`, arrays, canais/`async`, closures, variáveis globais, `while`/`for`,
  `match`, `try` nem tipos não escalares em assinaturas.
- **Nativo — argumentos**: até 6 argumentos inteiros/ponteiro e até 8
  flutuantes em registradores; argumentos além disso (na pilha) não são
  suportados. Chamadas variádicas definem `%al` com o número de registradores
  XMM usados; argumentos `f32` variádicos são promovidos a `f64`.
- **Nativo — layouts de endereço**:
  - Linux x86_64: vinculado em `0x400000` (não PIE), `_start` → `main` → `exit(60)`.
  - macOS x86_64: vinculado em `0x100000000` (não PIE), `LC_UNIXTHREAD` define `rip` = `main`.
  - Windows x86_64: `ImageBase` `0x140000000`, entry point = `main`, subsistema CUI.
- **Nativo — nenhum suporte a `argc`/`argv`.**
- **VM — limite e classes de argumentos**: até 6 argumentos por chamada; os
  argumentos devem ser todos inteiros/ponteiros ou todos flutuantes (misturar
  `printf("%d %f", ...)` na mesma chamada é rejeitado). Funções variádicas na
  VM aceitam apenas argumentos inteiros/ponteiros; retorno variádico precisa
  ser inteiro.
- **VM — `f32`**: a VM passa flutuantes como `f64` (ABI `double`); para
  funções C que esperam `float`, use a declaração `f32` apenas sabendo que a
  VM v0.5.3 não converte a ABI (no nativo `f32` é convertido corretamente).
- **Sem `unsafe`, endereço-de, desreferência ou aritmética de ponteiros**:
  ponteiros servem para trânsito de strings e valores opacos entre a linguagem
  e o C; não há como alocar buffers ou acessar `struct`s C diretamente.
- **Nenhum JIT**: a execução é via VM de bytecode (`fib run`) ou AOT
  (`fib build-native`).
- **Saída de `_print_float` nativo**: formata 6 casas decimais e trata
  `nan`/`inf`/`-inf`; valores finitos fora do intervalo de `i64` não são
  tratados especialmente.
- **`fib build`**: gera o contêiner `.fibc` com o bytecode; não há loader que
  execute `.fibc` diretamente (use `fib run` no fonte).

---

## 6. Resumo das entregas

| Etapa | Componente | Status |
|-------|-----------|-------------------|
| 3 | Compilador (`lexer`, `parser`, `type_checker`, `compiler`, `vm`) | Reutilizado pela CLI `fib run` / `fib build` |
| 4 | Testes automatizados (`cargo test`) | Acionados por `fib test` |
| 5 | CLI, formatador, gerenciador de pacotes | Entregue na Etapa 5 |
| 6 | Documentação completa | 13 páginas Markdown (2.103 linhas) |
| 6.5 | Compilação nativa AOT, GC, `build-native` | Entregue na v0.4 |
| 6.6 | Strings, ponto flutuante, `_print_float` no código nativo | Entregue na v0.5 |
| 6.7 | FFI C real (VM via `dlopen`/`dlsym`, nativo com ELF64 dinâmico/PLT/GOT) | Entregue na v0.5.3 |
| 6.8 | Compilação nativa multi-plataforma: ELF64 Linux, Mach-O macOS, PE32+ Windows | Entregue na v0.5.4 |

---
