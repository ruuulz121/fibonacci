# fibonacci

Linguagem de programação fibonacci e seu compilador `fib` (versão **0.30.1**), escritos em Rust usando apenas a biblioteca padrão (`std`).

## Recursos

- **Múltiplos arquivos / módulos e compilação incremental** (v0.10.0):
  `import util;`, `import util as u;`, `from util import { soma as s };`,
  `util::soma(...)`, visibilidade `pub`, ciclos detectados e cache persistente
  em `.fib_cache/v1` (recompila apenas os módulos afetados; `--no-cache` força
  build limpo). Exemplo: `fib run exemplos/modulos/main.fib`.
- **VM de bytecode**: `fib run arquivo.fib` — executa em qualquer plataforma com Rust.
- **Compilação nativa AOT**: `fib build-native arquivo.fib -o programa [-t <alvo>]`
  - `x86_64-linux` — ELF64 **estático freestanding** desde a v0.17.0: `_start`
    próprio, syscalls diretas (`write`/`exit`/`nanosleep`/`mmap`), heap bump
    sobre `mmap` — **sem libc, sem PLT, sem loader**. Com `extern "C"` volta a
    ser dinâmico (`libc.so.6`), pois o FFI exige símbolos externos.
  - `x86_64-macos` — Mach-O (libSystem via `dyld`; `malloc`/`calloc`/`nanosleep`
    via stubs PLT — syscalls diretas são bloqueadas pelo macOS)
  - `x86_64-windows` — PE32+ (build apenas; imports ainda não implementados —
    heap gera erro de compilação claro; I/O compila mas não executa em Windows
    real, alvo em construção)
- **FFI C real** (`extern "C"`): tipos primitivos, strings C, ponteiros e funções variádicas.
  - Na VM (`fib run`): resolução de símbolos via `dlopen`/`dlsym`.
  - No nativo (`fib build-native`): símbolos resolvidos pelo carregador dinâmico de cada SO.
- **Entrada do usuário**: `ler_linha(): string` lê uma linha do stdin (v0.5.5; na VM — o nativo ainda não gera chamadas explícitas).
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

- **v0.30.1** — **VM 5x mais rápida em cálculo (bug de hot loop)**: a flag de debug `FIB_DEBUG_VM` era lida via `std::env::var` **a cada opcode** do loop de dispatch — cada chamada fazia `getenv` sob lock global + varredura do environ (~60M getenv num laço de 10M iterações; perfilado com `sample`: 65% do tempo da VM). Agora é lida **uma vez** antes do laço (trace continua igual). Laço de 10M iterações: **18,26 s → 3,69 s**; benchmark de corrotinas (4×5M): **96,5 s → 7,34 s**. Mesmos resultados, 181 testes verdes. **Nota honesta de performance**: para cálculo pesado o caminho é o **compilador nativo** — no mesmo laço de 10M, o nativo faz em **0,01 s** (~370x mais rápido que a VM; ~700x no benchmark de corrotinas). A VM é a referência **semântica/portável** (roda em qualquer plataforma com Rust, determinística), não o alvo de performance; otimizações internas da VM continuam bem-vindas, mas nenhuma substituirá o nativo para workload pesado. 181 testes (sem novos — correção de comportamento interno).
- **v0.30.0** — **Pool de corrotinas paralelas no nativo**: corrotinas de nível main rodam num pool — worker 0 é a própria main thread (wait-loop) + **3 workers** (`clone` com `CLONE_THREAD` no ELF / `pthread_create` no Mach-O) desenfileiram da mesma fila global com spinlock; tabela de futuros do main vira global (spinlock `F_LOCK`); wakes do fluxo principal passam por slot dedicado (`WAKE` — o contexto da main só retoma na thread do main); corrotinas dentro de isolates mantêm o escalonamento local (bloco r15). Quadro da corotina cresce para 224 B (`loop_ctx@216` — o trampolim devolve o controle a quem desenfileirou) e **r12 vira sentinela** de "sou corotina". Correções achadas no caminho: WAKE envenenado (xchg com 1 deixava o slot com 1 → SEGV na próxima iteração), vazamento de `F_LOCK` no caminho "já concluído" do `await` (deadlock com workers — um await de futuro já pronto segurava o lock para sempre), escritas selvagens em `P_TAM`, polaridade invertida no `enfileirar` e vazamento de 8 B por iteração nos laços do escalonador. A VM segue cooperativa (determinística) — paralelismo é propriedade do backend nativo. 4 testes estritos novos (somas determinísticas, await encadeado, canal ordem-FIFO, estresse 16 tarefas): **72 estritos, 181 testes**. Prova de paralelismo: 4 tarefas pesadas (5M iterações cada) — VM 96,5 s vs nativo 0,02 s (user 0,07 s — 4 threads).
- **v0.29.0** — **Closures async**: `async fn(...)` como expressão nos dois backends — a chamada cria corrotina + futuro (`await` desempacota), fire-and-forget drenado; VM: dispatch em runtime; nativo: rastreamento estático + env no frame da corrotina; corrige `nova_corotina` devolvendo o env no lugar do id do futuro (segundo `await` lia a future errada; capturas causavam segfault); 68 estritos, 177 testes.
- **v0.28.0** — **Closures: inferência + campo-método + portabilidade**: retorno de closure **sem anotação** inferido nos dois backends (type checker: pontos fixos com rigidez; nativo: espelho sintático — corrige a divergência pré-existente de closures sem anotação); `p.f()` estilo método para campos closure; **closures atravessam `spawn`** nos dois backends (VM: capturas `Arc<Mutex>` no chunk clonado; nativo: heap compartilhado); 62 estritos, 171 testes.
- **v0.27.0** — **Closures completas nos dois backends**: chamada imediata (`(fn(){...})()`), por índice/expressão (`fs[0]()`), por campo de struct (`let c = p.f; c()` — structs aceitam campos `fn(...)`) e **recursão via closure** (pré-registro da variável como célula antes do inicializador; requer retorno anotado); scanner de capturas trata o callee de chamada como livre candidato; 56 estritos, 165 testes.
- **v0.26.0** — **Corrotinas dentro de isolates**: cada isolate tem o PRÓPRIO escalonador (nativo: estado por bloco em **r15** — filas/futuros/contextos; fire-and-forget drenado antes do isolate concluir); rendezvous de canal só entre corrotinas do mesmo escalonador (`esperando_sched`), entre escalonadores só bufferiza; **correções na VM**: disciplina de pilha do `RetornarFuncao` (retornos Unit empilham Unidade — corrotinas gravavam valor estranho no futuro) e corrotina sem aguardador não deixa valor na pilha (join devolve o retorno do alvo); 51 estritos, 160 testes.
- **v0.25.0** — **Join tipado**: `join(h)` devolve o resultado com o tipo de retorno do alvo do `spawn` quando o handle é rastreado (`let h = spawn f(...)` ou `join(spawn f())`) — aritmética e impressão com o tipo certo (`bool`/`char`/`float`/`string`) nos dois backends; nativo aceita `f64`/`string` como retorno de isolate; **correções**: VM — `print(char)` imprimia o código (agora imprime o caractere); nativo — `print(Unit)` imprime `()` (paridade com a VM); 48 estritos, 157 testes.
- **v0.24.0** — **Paralelismo real no nativo**: `spawn`/`join` com isolates (threads do SO — `clone` no ELF / `pthread_create` no Mach-O, pilha de 1 MiB); contexto de 256 bytes no heap (status/resultado/erro); `_fib_error` direciona erros de isolate ao contexto (fronteira `MAGIC_ISO` na cadeia de `rbp`) → erro capturável no `join` ("isolate: \<msg\>"); canais entre isolates com spinlock global + heap atômico (`lock cmpxchg`); `join` tipado estaticamente como Inteiro (retorno do alvo escalar/Unit — limitações documentadas). **Correção na VM**: `recv` entre isolates podia descartar mensagem quando o receptor chegava antes do send (contagem de isolates vivos agora é global no registro compartilhado); 43 estritos, 151 testes.
- **v0.23.0** — **Paralelismo real na VM**: `spawn nome(args)`/`join(h)` com isolates (thread + VM própria, modelo Erlang/Web Workers); registro de canais compartilhado (`Arc<Mutex>` + `Condvar`); `Valor: Send` (`Rc`→`Arc`); erro de isolate capturável no `join`; nativo dá erro claro (fase futura); 143 testes.
- **v0.22.0** — **Closures no nativo** (paridade estrita: células de captura no heap, env `{n, células}`, chamada indireta com env em r10, corpo diferido) + **correção do bug histórico do `while` nativo** (condição compilada uma vez — laços com condição mutável giravam para sempre; descoberto pelos testes de closure em laço); 38 estritos, 132 testes.
- **v0.21.0** — **Closures/upvalues na VM**: lambdas `fn(params): tipo { ... }` com captura por referência (células compartilhadas — contador, fábricas que sobrevivem ao frame), tipos de função `fn(...): ...`, aninhamento com re-exporto, erros capturáveis; opcodes `CriarFechamento`/`ChamarFechamento`/`Celular`; nativo dá erro claro (fase futura); 123 testes.
- **v0.20.0** — **Captura de erros entre frames (unwinding)** nos dois backends: VM desempilha frames e propaga ao chamador (`chamador` no frame); nativo com `_fib_error` + registro global de blocos `try` percorrendo a cadeia de `rbp`; corrotinas são fronteiras (erro não capturado em corrotina = erro do programa). 6 testes estritos novos (31 estritos, 111 testes).
- **v0.19.0** — **Fase 2: módulo `fs` na VM** (`ler_arquivo`/`escrever_arquivo`/`existe` via `std::fs`, erros capturáveis com `try/handle`; nativo dá erro claro); 104 testes.
- **v0.18.0** — **Fase 1 (time): `time::agora(): i64`** — primeiro built-in com namespace (mecanismo da Fase 0 validado de ponta a ponta); VM (`SystemTime`) e nativo (`gettimeofday`: syscall 96 no ELF freestanding, libSystem via PLT no Mach-O); conformidade por invariantes (25 estritos, 97 testes). `time::dormir` aguarda definição de semântica (suspensão de corotina).
- **v0.17.1** — **Fase 0: registro genérico de built-ins** (`src/builtins.rs`: tabela única consultada por type checker, compilador e VM; ids estáveis; resolução `modulo::funcao` → built-in `"modulo.funcao"` como fallback, sem alterar imports de usuário); 96 testes.
- **v0.17.0** — **ELF Linux estático freestanding**: `_start` próprio, syscalls diretas, heap bump sobre `mmap` (`_fib_alloc`/`_fib_calloc`); sem libc, sem PLT, sem loader. macOS mantém libSystem via PLT (delegação); Windows passa a dar erro de compilação claro ao usar heap.
- **v0.16.0** — **`dormir(ms)`** na linguagem (VM: `thread::sleep`; nativo: `nanosleep` com `timespec` em slots do frame); pausa o programa inteiro (modelo cooperativo); 90 testes.
- **v0.15.0** — **Escalonador de corotinas no nativo**: `async/await` (troca de contexto manual, pilha de 256 KiB por corotina, futuros com rendezvous, fire-and-forget) e **canais CSP** (`send`/`recv` com suspensão); TODOS os 23 testes de conformidade executam o binário nativo, 89 no total.
- **v0.14.0** — Dispatch de **traits/`impl`** no **nativo** (`obj.metodo(args)`, despacho estático `Tipo.metodo`), campos float em structs e **concatenação de float** (`"x=" + 0.3`); conformidade estrita ampliada para 19 testes, 88 no total.
- **v0.13.0** — `array_tamanho`/`array_empurrar` (semântica de valor, como na VM) e structs/arrays (`Vec<T>`) como **parâmetro/retorno** no **nativo**; conformidade estrita ampliada para 17 testes, 86 no total. Concatenação de float no nativo fica para o próximo passo (exige *shortest round-trip* para paridade exata).
- **v0.12.0** — `try/handle` e `?` no **nativo** via unwinding em tempo de compilação (captura divisão por zero, índice fora dos limites e `?` em nulo; erro não capturado encerra com mensagem no stderr); conformidade estrita ampliada para 15 testes, 84 no total.
- **v0.11.0** — `match`, arrays (`[...]`/`arr[i]`), structs (criação + campo) e concatenação texto+número/bool/nulo gerados no **nativo** com paridade estrita à VM; conformidade ampliada para 12 testes estritos, 83 testes.
- **v0.10.1** — Conformidade VM/nativo verificada por execução real: Mach-O macOS executável (enlace dinâmico libSystem, `LC_MAIN`, fixups), float e concatenação de strings idênticos à VM, suíte de conformidade estrita, 80 testes.
- **v0.10.0** — Módulos multi-arquivo de verdade (`import`, `from ... import`, alias, `pub`, namespace `::`, mangling, ciclos) e compilação incremental (cache de AST e de artefatos), 80 testes.
- **v0.9.1** — Gerenciamento de memória integrado: `gc_objetos` para rastreamento, coleta mark-and-sweep automática, 57 testes.
- **v0.9.0** — Traits e `impl` funcionais na VM (`trait`/`impl for`, `self`, dispatch via `ChamarMetodo`, 53 testes).
- **v0.8.1** — Gerenciamento de memória real: diagnóstico honesto (valores não vazam — posse/Rc), correção do vazamento dos registros canais/futuros (mark-and-sweep próprio), `runtime.rs` morto removido, 49 testes.
- **v0.8.0** — Auditoria completa: `try/handle` captura erros de verdade (handler vincula `e`), `break`/`continue` implementados, `?` consertado, corrotinas `async/await` executando, canais CSP com rendezvous real, concatenação de strings, documentação auditada, 45 testes.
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

## Status real dos recursos (v0.30.1)

Auditoria completa com testes em [`documentacao/13-status-funcionalidades.md`](documentacao/13-status-funcionalidades.md).
Resumo do que **funciona de verdade** (181 testes automatizados passando):

- ✅ Funções, `print`/`println`, `if/else if/else`, `while`, `loop`, **`break`/`continue`**
- ✅ **`match`** com literais, curinga `_` e identificadores — na VM **e no nativo**
- ✅ **Arrays** (`[...]`, `arr[i]`, `array_tamanho`, `array_empurrar`) na VM **e no nativo**; structs/arrays como parâmetro/retorno no nativo
- ✅ **Structs** (`struct`, criação, acesso a campos) na VM **e no nativo**
- ✅ **`try/handle` com captura real de erros** — `handle e => { ... }` vincula a mensagem; na VM **e no nativo** (divisão por zero, índice fora dos limites, `?` em nulo); **desde a v0.20.0 a captura atravessa frames** (erro em função chamada dentro de `try` é capturado pelo chamador — unwinding nos dois backends; corrotinas são fronteiras: erro não capturado em corrotina encerra o programa)
- ✅ **Operador `?`** — propaga `Null` como erro capturável; na VM **e no nativo**
- ✅ **Corrotinas `async/await`** executando na VM **e no nativo** (escalonador de corotinas com troca de contexto manual, futuros com rendezvous, fire-and-forget)
- ✅ **Canais CSP** (`canal_novo`, `send`, `recv`) com rendezvous real na VM **e no nativo** (`recv` suspende a corotina até um `send`)
- ✅ **Traits/`impl`** funcionais na VM (dispatch via `ChamarMetodo`) **e no nativo** (despacho estático `Tipo.metodo`)
- ✅ **Módulos multi-arquivo** (`import`, `from ... import`, alias, `pub`, namespace `::`) e **compilação incremental** (cache de AST e de artefatos)
- ✅ Concatenação de strings (`"Olá, " + nome`, `"v=" + 7`, `"b=" + true`, `"x=" + 0.3`) na VM **e no nativo**; **`dormir(ms)`** nos dois (pausa o programa inteiro — modelo cooperativo)
- ✅ **`time::agora(): i64`** (ms desde o epoch) — primeiro built-in com namespace, na VM **e no nativo** (ELF freestanding via syscall 96; Mach-O via libSystem)
- ✅ **Módulo `fs` na VM**: `fs::ler_arquivo`/`fs::escrever_arquivo`/`fs::existe` (`std::fs`; falha de I/O = erro capturável com `try/handle`) — nativo dá erro de compilação claro apontando para a VM
- ✅ **Closures/upvalues na VM e no nativo** (v0.21.0/v0.22.0/v0.27.0/v0.28.0): lambdas `fn(params): tipo { ... }` com captura por referência (células compartilhadas — padrão contador e fábricas), tipos de função `fn(...): ...`, aninhamento com re-exporto; nativo com objeto `{código, env}` no heap e chamada indireta. **Chamadas completas** (v0.27.0): por variável, imediata (`(fn(){...})()`), por índice/expressão (`fs[0]()`), por campo de struct (`let c = p.f; c()` ou `p.f()`). **v0.28.0**: retorno **sem anotação inferido** (inclusive em recursão), **closures atravessam `spawn`** (portáveis nos dois backends). **v0.29.0 — closures `async`**: `async fn(...)` como expressão — corrotina + futuro (`await` desempacota), fire-and-forget drenado, nos dois backends
- ✅ **Paralelismo real na VM e no nativo** (v0.23.0/v0.24.0): `spawn nome(args)`/`join(h)` com isolates (VM: thread + instância própria de VM; nativo: thread do SO com pilha de 1 MiB — `clone`/`pthread_create`), comunicação por canais compartilhados ou resultado do join; erro de isolate vira erro capturável no `join` nos dois; spawn aninhado funciona. **Join tipado** (v0.25.0): handle rastreado (`let h = spawn f(...)`) faz `join(h)` devolver o resultado com o tipo de retorno de `f` — aritmética e impressão com o tipo certo nos dois backends; no nativo o retorno do alvo pode ser escalar (inteiro/bool/char/f64), string ou Unit. **Corrotinas dentro de isolate** (v0.26.0): cada isolate tem o próprio escalonador (nativo: estado por bloco em r15); fire-and-forget drenado antes do isolate concluir. **Pool de corrotinas paralelas no nativo** (v0.30.0): corrotinas de nível main desenfileiram de uma fila global atômica — worker 0 é a própria main thread e 3 workers extras (threads do SO) as executam em paralelo; a VM permanece cooperativa (determinística) — limitações e contrato de corrida em `13-status`
- ⚠️ `ler_linha()`, `string_para_inteiro`, `inteiro_para_string`: **na VM** — o backend nativo ainda não gera chamadas explícitas a essas três (lacuna pré-existente documentada em `13-status`); a conversão implícita via `+` funciona nos dois
- ✅ **FFI C real** (`extern "C"`) na VM (dlopen/dlsym) e no compilador nativo
- ✅ Compilação nativa x86_64: Linux (**ELF64 estático freestanding**), macOS (Mach-O), Windows (PE32+)
- ✅ **Conformidade VM × nativo verificada por execução real**: TODOS os 72 testes de conformidade executam o binário nativo e comparam stdout **e** código de saída com a VM (funções, controle, aritmética, float, strings, `match`, arrays, structs, concatenação, `try/handle` com captura entre frames, `?`, traits/`impl`, `async/await`, canais, `dormir`, `time::agora`, módulos, `spawn`/`join` com isolates, canal entre isolates, join tipado — `bool`/`char`/`float`/`string`/aritmética — corrotinas dentro de isolate, closures completas — imediata/índice/campo/recursiva, inferidas, de campo-método, via spawn e async, pool paralelo — somas determinísticas, await encadeado, canal ordem-FIFO e estresse)

O que ainda é **parcial ou inexistente** (sem anúncio inflado):

- ⚠️ Na **VM** as corrotinas são cooperativas (uma por vez — determinismo). No **nativo** há duas formas de paralelismo real: **isolates** (`spawn`/`join`, v0.23.0 na VM / v0.24.0 no nativo — paralelismo de núcleo) e o **pool de corrotinas** (v0.30.0 — corrotinas de nível main rodam em 4 threads: worker 0 é a main thread + 3 workers; paralelismo de tarefas). `join` é tipado desde a v0.25.0: handle rastreado (`let h = spawn f(...)` ou `join(spawn f())`) devolve o resultado com o tipo de retorno de `f` — aritmética e impressão com o tipo certo nos dois backends; handle não rastreado (ex.: passado por parâmetro) cai no tipo dinâmico (VM)/Inteiro (nativo). Corrotinas rodam dentro de isolates desde a v0.26.0 (escalonador por isolate) — mas corrotinas entre isolates não se comunicam por suspensão: rendezvous de canal só entre corrotinas do MESMO escalonador (entre isolates, mensagens vão ao buffer)
- ⚠️ Closures (v0.21.0→v0.29.0): chamadas completas, recursão (com ou sem anotação — inferida por pontos fixos/síntese), passagem via `spawn` e **`async`** funcionam nos dois backends. Ainda: no nativo, closure async **sem rastreamento estático** (fluindo por parâmetro/expressão) cai no caminho síncrono (o corpo roda na hora — documentado; a VM despacha em runtime); chamada por expressão com callee não-literal devolve o resultado como inteiro no nativo (a VM despacha dinamicamente); aritmética mista int×float não é suportada no nativo (limitação pré-existente — a VM promove)
- ⚠️ GC generacional acoplado aos valores não existe — e não é necessário: posse/`Rc` liberam os valores e os registros canais/futuros têm mark-and-sweep próprio; `gc.rs` é um heap experimental standalone
- ⚠️ Traits/generics: parser e verificação de `impl Trait for Tipo` existem, mas generics não são verificados. JIT: não existe.

## Limitações conhecidas da v0.30.1

- Desenvolvido e validado em **macOS x86_64** (o binário nativo macOS executa e passa na conformidade estrita completa). Os binários para Linux (ELF estático) e Windows (PE32+) são gerados no cross-compile; o ELF foi validado estruturalmente (ET_EXEC, sem PT_INTERP/PT_DYNAMIC, desmontagem conferida) mas **não executado aqui** — teste no destino antes de produção. Isso inclui o runtime de isolates no Linux (`clone`/`mmap`/`wait4` validados por desmontagem, não por execução).
- Isolates no nativo (v0.24.0–v0.26.0): o retorno do alvo de `spawn` pode ser escalar (inteiro/bool/char/f64), string ou Unit (struct/array dão erro de compilação claro); no máximo 6 argumentos inteiros/ponteiro + 8 flutuantes; closures não são portáveis; pilhas de isolate não são devolvidas ao término; `join` com handle inválido é comportamento indefinido (sem guarda); o join tipado exige handle rastreado (`let h = spawn f(...)` ou `join(spawn f())`) — handle não rastreado devolve Inteiro. Corrotinas rodam dentro de isolates (v0.26.0), mas o rendezvous de canal só existe entre corrotinas do mesmo escalonador — entre isolates as mensagens vão ao buffer (recv em polling/suspensão local).
- **Performance da VM × nativo (nota honesta, v0.30.1)**: a VM é a referência semântica e portável — para cálculo pesado, o caminho é o **compilador nativo** (~370x mais rápido num laço de 10M iterações: 3,69 s na VM vs 0,01 s no nativo; a v0.30.1 tirou a VM de 18,26 s para 3,69 s nesse laço, mas nenhuma otimização de interpretador alcança a velocidade de código compilado). Programas com processamento intensivo devem usar `fib build-native`.
- Pool de corrotinas do nativo (v0.30.0): workers extras são **fixos (3)** — não há detecção de núcleos; a fila do pool tem 4096 slots (cheia = produtor pausa girando); pilhas de corotina (256 KiB cada) **não são devolvidas** ao bump heap (stress tests devem ficar modestos — ~100-200 tarefas cabem em 64 MiB); `print` de tarefas paralelas entrelaça na ordem de execução (não determinística — testes estritos usam somas/ordens fixas); corrotinas que compartilham células mutáveis são **responsabilidade do programador** (modelo Go — comunique-se por canais/futuros); o ELF com workers (`CLONE_THREAD`) foi validado por desmontagem, não por execução (sem Linux no ambiente de desenvolvimento).
- Heap nativo (Linux) é **bump allocator sobre `mmap` (64 MiB), sem `free`/GC**: laços que alocam repetidamente (ex: `array_empurrar` em loop longo) podem esgotá-lo — o programa aborta com "fib: heap esgotado" em vez de corromper memória. A VM não tem esse limite (posse/`Rc` liberam valores).
- Binários nativos gerados em uma plataforma não rodam em outra; execute `fib run` para portabilidade ou compile no alvo desejado.
- VM: sem mistura de argumentos inteiros/ponteiros e flutuantes na mesma chamada FFI variádica.
- Nativo: sem argumentos na pilha, sem `argc`/`argv`, sem `enum`/globais mutáveis. `match`, arrays, structs (criação + campo) desde a v0.11.0, `try/handle`/`?` desde a v0.12.0, `array_tamanho`/`array_empurrar` + structs/arrays como parâmetro/retorno desde a v0.13.0, dispatch de traits + concatenação de float desde a v0.14.0 e `async/await` + canais desde a v0.15.0 são gerados.
- Canais: sempre síncronos (`canal_novo()` sem capacidade); `recv` tipado como `Unit`.
- Módulos: `pub const` com valor literal é inlinado; constantes não literais e globais mutáveis entre módulos não são suportadas no nativo.
