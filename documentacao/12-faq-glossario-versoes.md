# 12. FAQ, glossário, versionamento e changelog

## 12.1 Perguntas frequentes

**P: fibonacci é interpretada ou compilada?**  
R: É compilada para bytecode e executada por uma VM (máquina virtual) própria (`fib run`), e também pode ser compilada AOT para x86_64 Linux com `fib build-native`, gerando ELF64 estático ou dinâmico. JIT ainda não está implementado.

**P: Por que usar garbage collection em vez de ownership?**  
R: Para sistemas grandes com muitos desenvolvedores, o GC reduz bugs de uso-pós-liberação e vazamentos, simplificando a manutenção. O custo são pausas de coleta, mitigadas por um GC geracional.

**P: Posso chamar bibliotecas C?**  
R: Sim. Declare as funções em um bloco `extern "C"` e chame-as diretamente, sem `unsafe`. Na VM (`fib run`) os símbolos são resolvidos via `dlopen`/`dlsym`; no compilador nativo (`fib build-native`) o binário vira um ELF64 dinâmico linkado a `libc.so.6` (seções `.dynsym`, `.rela.dyn`, `.got`, `.plt`). As limitações de tipos, argumentos e bibliotecas estão em `documentacao/05-referencia-tecnica.md`.

**P: Existe herança de classes?**  
R: Não. fibonacci favorece composição com `struct` e polimorfismo com `trait` + `dyn`.

**P: Como funcionam os genéricos?**  
R: São suportados em `struct`, `enum`, `fn` e `trait`. São invariantes por padrão.

**P: O que significa `Unit`?**  
R: É o tipo vazio, semelhante a `void` em outras linguagens. Uma função que não retorna valor significativo tem retorno `Unit`.

**P: Posso usar `null`?**  
R: Sim, o tipo `Null` existe, principalmente para interoperabilidade com C. Para valores opcionais, prefira `Option<T>`.

**P: Como tratar erros sem exceções?**  
R: Use `Result<T, E>`, o operador `?` para propagação e `try` / `handle` para tratamento local.

## 12.2 Glossário

| Termo | Significado |
|-------|-------------|
| AST | Árvore Sintática Abstrata, representação interna do código-fonte. |
| Bytecode | Instruções de baixo nível executadas pela VM fibonacci. |
| Canal (`Chan`) | Estrutura de passagem de mensagem entre corrotinas (modelo CSP). |
| Closure | Função que captura variáveis do escopo envolvente. |
| Corrotina | Função assíncrona que pode ser suspensa e retomada (`async`/`await`). |
| FFI | Interface de função externa, usada para chamar bibliotecas C. |
| GC | Garbage Collector, gerenciador automático de memória. |
| Manifesto | Arquivo `lume.toml` que declara o pacote e suas dependências. |
| Módulo | Um arquivo `.fib` com declaração `package`. |
| Pacote | Conjunto de módulos sob um mesmo nome, definido em `lume.toml`. |
| Pattern matching | Comparação de padrões com `match`, usada em enums e fluxo de controle. |
| Trait | Contrato de métodos que tipos podem implementar (semelhante a interface). |
| VM | Máquina Virtual que interpreta o bytecode fibonacci. |

## 12.3 Versionamento

O projeto segue versionamento semântico simplificado (`MAJOR.MINOR.PATCH`):

- **MAJOR**: mudanças incompatíveis na linguagem ou ferramentas.
- **MINOR**: novos recursos retrocompatíveis.
- **PATCH**: correções de bugs retrocompatíveis.

Versão atual: **0.7.6** (pré-lançamento, API instável).

## 12.4 Changelog

### v0.1.0
- Compilador inicial em Rust: léxico, sintaxe, verificador de tipos, compilador para bytecode.
- VM interpretadora baseada em pilha.
- Biblioteca padrão mínima: `io`, `json`, `net`, `fs`, `time`, `test`, `collections`, `string`.
- CLI `fib` com comandos: `run`, `build`, `test`, `fmt`, `new`, `add`, `install`.
- Formatador `fib fmt` com regras de estilo básico.
- Gerenciador de pacotes com manifesto `lume.toml` e registry local.
- Documentação completa (12 seções).

### v0.2.0 (entregue)
- Compilador em Rust: léxico, sintaxe, verificador de tipos, compilador para bytecode.
- VM interpretadora baseada em pilha.
- Biblioteca padrão mínima: `io`, `json`, `net`, `fs`, `time`, `test`, `collections`, `string`.
- CLI `fib` com comandos: `run`, `build`, `test`, `fmt`, `new`, `add`, `install`.
- Formatador `fib fmt` com regras de estilo básico.
- Gerenciador de pacotes com manifesto `lume.toml` e registry local.
- Documentação completa (12 seções).

### v0.4.0 (entregue)
- Compilador AOT nativo x86_64 com emissão de binários ELF64.
- Garbage Collector mark-and-sweep com gerações.
- Binários autocontidos sem dependência de libc.
- `print`/`println` com suporte a inteiros no código nativo.
- Comando `fib build-native`.

### v0.5.0 (entregue)
- Strings em código nativo (seção `.rodata`).
- Ponto flutuante f32/f64 com instruções SSE (xmm registers).
- Rotina `_print_float` para impressão de float64.
- Operações aritméticas de ponto flutuante (add, sub, mul, div) para literais.

### v0.5.3 (entregue)
- **FFI C real** com `extern "C"` (sem `unsafe`): tipos primitivos, strings C, ponteiros e funções variádicas.
- Na VM (`fib run`): resolução dinâmica de símbolos com `dlopen`/`dlsym` e chamada pela ABI do sistema anfitrião.
- No compilador nativo (`fib build-native`): ELF64 dinâmico para Linux x86_64 com `.interp`, `.hash`, `.dynsym`/`.dynstr`, `.rela.dyn` (`R_X86_64_GLOB_DAT`), `.got`, `.plt` e `.dynamic` (`DT_NEEDED libc.so.6`); stubs PLT por função externa.
- Programas sem `extern "C"` continuam gerando ELF64 estático e autocontido, sem libc.
- Correções: tamanho de frame nativo baseado no pico de slots, salto relativo de 16 bits na VM, `print`/`println` e atribuições/atribuições compostas em variáveis locais na VM.

### v0.7.6 (atual)
- **`try/handle` com captura de erros em runtime**: handlers são registrados na pilha e erros podem ser capturados
- **29 testes automatizados** passando (6 unitários + 3 FFI + 6 floats + 7 arrays/structs + 7 match/try)
- **`match` totalmente funcional**: todos os casos de teste passam
- **Formatação limpa de floats**: `print(0.1 + 0.2)` imprime `0.3`

### v0.7.5 (entregue)
- **Formatação limpa de floats**: `print(0.1 + 0.2)` agora imprime `0.3` em vez de `0.30000000000000004`
- **26 testes automatizados** passando (6 unitários + 3 FFI + 6 floats + 7 arrays/structs + 4 match)
- **`match` totalmente funcional**: todos os casos de teste passam
- **`try/handle` estrutura compilada**: corpo do `try` é executado (captura de erros em runtime ainda limitada - TODO)

### v0.7.4 (entregue)
- **Formatação limpa de floats**: `print(0.1 + 0.2)` agora imprime `0.3` em vez de `0.30000000000000004`
- **26 testes automatizados** passando (6 unitários + 3 FFI + 6 floats + 7 arrays/structs + 4 match)
- **`match` totalmente funcional**: todos os casos de teste passam

### v0.7.3 (entregue)
- **`match` funcional**: pattern matching com literais inteiros, curinga (`_`) e identificadores. Compilado com saltos condicionais eficientes.
  - ✅ Funciona: padrões iniciais, padrões do meio, curinga como último padrão, múltiplos padrões
  - ✅ Todos os casos de teste passam (26 testes automatizados)
- **`try/handle` estrutura compilada**: estrutura `try { } handle e => { } else { }` é compilada e o corpo do `try` é executado. Captura de erros em runtime ainda é limitada (TODO para versão futura).
- **7 testes de integração** (`tests/match_try_integracao.rs`): match com literais, variáveis, curinga, try/handle/else, combinações.

### v0.7.2 (entregue)
- **`array_empurrar` retorna o tipo correto** (o array passado como primeiro argumento, não `Unit`); antes isso causava erro de tipo ao indexar o resultado.
- **7 testes de integração de Arrays/Structs** (`tests/arrays_structs_integracao.rs`): criação, indexação, tamanho, empurrar, campos mistos, erros sem travar.
- **Testes paralelos estáveis**: contador atômico nos nomes de arquivos temporários (evita colisão ao rodar em paralelo).

### v0.7.1 (entregue)
- **Builds pré-compilados do compilador** para os três sistemas: Linux x86_64 (musl estático), macOS x86_64 e Windows x86_64 (PE32+ via Zig/MinGW).
- **Shim `dlopen`/`dlsym`/`dlerror` no Windows** sobre `LoadLibraryA`/`GetProcAddress`, permitindo que o FFI e o compilador linkem no Windows.
- Correção: `dl` linkado apenas no Linux glibc (não no musl, onde faz parte do libc).

### v0.7.0 (entregue)
- **Ponto flutuante robusto na VM**: aritmética `f32`/`f64` completa.
- **Promoção automática int/float** e comparações mistas.
- **Formatação limpa de floats** e 6 testes de integração.
- **Backend nativo macOS Mach-O** (experimental).

### v0.6.0 (entregue)
- **Arrays `[...]`**: `CriarArray`, `Índice` (leitura de elementos), `array_tamanho`, `array_empurrar`.
- **Structs**: `CriarEstrutura`, `AcessoCampo` (leitura de campos).
- **`match`**: implementação completa com saltos condicionais para padrões literal inteiro, curinga `_` e identificador.
- **Conversões**: `string_para_inteiro()`, `inteiro_para_string()`.
- Todas as funcionalidades testadas e funcionando na VM.

### v0.5.7 (entregue)
- **Documentação de versionamento SemVer**: MAJOR.MINOR.PATCH com exemplos de quando usar cada um.
- **Lista de recursos não implementados**: Arrays, Structs, match, io::ler_linha, conversões.

### v0.5.6 (entregue)
- **Laços de repetição `while` e `loop`**: suporte a laços com saltos relativos de 16 bits.
- Implementado em: `ast.rs` (novos variantes `Comando::While` e `Comando::Loop`), `parser.rs` (`parse_while_comando`, `parse_loop_comando`), `type_checker.rs` (validação de condição booleana para `while`), `compiler.rs` (emissão de saltos `Pulo`/`PuloSeFalso`), `vm.rs` (execução de saltos relativos com `i16` com sinal).
- Correção crítica: `ler_endereço()` na VM agora retorna `i16` com sinal, permitindo saltos para trás (necessários para laços).

### v0.5.5 (entregue)
- **Built-in `ler_linha(): string`**: lê uma linha do stdin e retorna como texto, permitindo programas interativos (calculadora, login, formulários).
- Implementado em: `runtime.rs` (registro da nativa), `vm.rs` (`ler_linha_nativa()` + opcode ID 2), `type_checker.rs` (ass `ler_linha(): string`), `compiler.rs` (emissão `ChamadaNativa` ID 2).

### v0.5.4 (entregue)
- **Compilação nativa multi-plataforma**: ELF64 para Linux x86_64, Mach-O para macOS x86_64 e PE32+ para Windows x86_64, sem ferramentas externas (sem `ld`, `as`, `cl.exe`).
- Alvos CLI: `x86_64-linux` (padrão), `x86_64-macos`, `x86_64-windows`.
- FFI C real em todas as plataformas: símbolos resolvidos pelo carregador dinâmico de cada SO (dyld no macOS, Import Address Table no Windows).
- Layouts de endereço: Linux `0x400000`, macOS `0x100000000`, Windows `0x140000000`.
- Limitações conhecidas: VM sem mistura de argumentos inteiros/ponteiros e flutuantes; nativo sem argumentos na pilha, sem `argc`/`argv`, sem `struct`/`enum`/arrays/globals; execução final de binários nativos deve ser feita na plataforma correspondente.

### v1.0.0 (planejado)
- API da linguagem estável.
- JIT básico para aceleração de loops quentes.
- Biblioteca padrão estabilizada.
- Gerenciador de pacotes com registry remoto.
