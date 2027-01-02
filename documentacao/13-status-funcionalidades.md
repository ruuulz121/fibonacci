# 13. Status das Funcionalidades (auditoria v0.23.0)

Este documento confirma, **com testes automatizados e programas de exemplo
executados**, o status de implementação das construções da linguagem fibonacci
na versão **0.23.0**. Nada aqui é especulação: cada item marcado com ✅ foi
verificado nesta versão rodando `cargo test --release` (90 testes) ou
executando os programas de `exemplos/`.

## ✅ Funcionalidades completas e testadas

### Funções
- **Declaração**: `fn nome(param: tipo): retorno { ... }`
- **Chamada**: `nome(arg1, arg2)` — argumentos empilhados, frame próprio na VM
- **Retorno**: `return valor;`
- **Múltiplos parâmetros**: suportado
- **Funções aninhadas**: não suportadas (declaração só no nível superior)

Verificado nos testes de integração e em `exemplos/`.

### Impressão (`print` / `println`)
- **`print(valor)`**: imprime sem quebra de linha; aceita todos os tipos
- **`println(valor)`**: imprime com quebra de linha
- **Floats**: formatação limpa (`0.1 + 0.2` imprime `0.3`, não
  `0.30000000000000004`) — teste `float_formatacao_limpa`

### Pattern matching (`match`)
- Padrões: literais inteiros, curinga `_`, identificadores
- Compilado com saltos condicionais; todos os casos de teste passam
  (4 testes em `match_try_integracao.rs`)

### Estruturas de controle
- **`if` / `else if` / `else`** encadeado (corrente de `PuloSeFalso` + `Pulo`)
- **`while`** com condição booleana
- **`loop`** infinito
- **`break`** e **`continue`** (v0.8.0): funcionam de verdade na VM **e** no
  compilador nativo. Antes eram ignorados. Testes: `break_interrompe_while`,
  `continue_pula_iteracoes`, `break_em_loop_infinito`

### Arrays
- Criação `[1, 2, 3]`, acesso `arr[i]`, `array_tamanho(arr)`,
  `array_empurrar(arr, item)`
- Índice fora dos limites gera erro **capturável** por `try/handle`

### Structs
- `struct Nome { campo: tipo, ... };`, criação `Nome { x: 1 }`, acesso `obj.campo`
- 7 testes em `arrays_structs_integracao.rs`

### Tratamento de erros (`try/handle`) — **captura real desde v0.8.0**
```fibonacci
try {
    let arr = [1, 2, 3];
    print(arr[10]);              // erro em runtime
} handle e => {
    print("capturado: ");
    print(e);                    // `e` é vinculado à mensagem do erro
    print("\n");
}
```
- A VM registra o handler (IP + marca da pilha) no `Tentar`; em erro, faz
  unwind da pilha até a marca, salta para o handler e empilha a mensagem
- `handle e => { ... }` **vincula `e`** (tipo `string`) a uma variável local
- `handle _ => { ... }` descarta a mensagem
- `try/handle` aninhados: o handler mais interno captura primeiro
- Erro sem handler no frame encerra o programa com a mensagem original
- **Limitação**: captura dentro do mesmo frame (erro em função chamada por
  dentro do `try` não traversa o frame — propaga como erro de execução)
- **Nativo**: `try/handle` ainda não é gerado em código nativo; o compilador
  reporta erro claro ("expressão não suportada em código nativo")
- Testes: `try_captura_erro_de_indice`, `try_divisao_por_zero_capturada`,
  `try_sem_erro_handler_nao_executa`, `try_aninhado_handler_interno_captura`,
  `handler_curinga_descarta_mensagem`

### Operador `?` (propagação) — **real desde v0.8.0**
```fibonacci
try {
    let n = string_para_inteiro("abc")?;  // null → erro capturável
} handle e => {
    print(e);  // "valor nulo propagado com '?'"
}
```
- `?` sobre valor `Null` levanta erro capturável por `try/handle`
- `?` sobre valor não-nulo passa sem alteração
- Antes, `?` descartava o operando e estourava a pilha — corrigido
- Teste: `interrogacao_propaga_nulo_para_handler`

### Corrotinas (`async`/`await`) — **executam de verdade desde v0.8.0**
```fibonacci
async fn dobra(x: i32): i32 {
    return x * 2;
}
fn main(): Unit {
    let f = dobra(21);   // cria corrotina + Futuro
    let r = await f;     // suspende até concluir
    print(r);            // 42
}
```
- `async fn` parseava incorretamente (erro de sintaxe) — **corrigido**
- Chamada de `async fn` gera `ChamarAsync`: cria frame de corrotina, enfileira
  no escalonador e devolve `Valor::Futuro`
- `await` suspende o frame atual; quando a corrotina retorna, o futuro é
  concluído e o awaiter retoma com o valor
- Corrotinas pendentes sem `await` são executadas antes do fim (fire-and-forget)
- Exemplo executável: `exemplos/async_basico.fib`
- Testes: `async_await_retorna_valor`, `async_multiplas_corrotinas`
- **Limitações**: não há `dormir()`/sleep nativo (interleaving só em pontos de
  bloqueio); `await` é suportado em `main` e em `async fn`

### Canais CSP (`canal_novo`, `send`, `recv`) — **funcionais desde v0.8.0**
- `send(c, v)`: com receptor bloqueado, entrega direta (rendezvous); senão
  bufferiza. **Bug crítico corrigido**: `send` como expressão de instruct
  estourava a pilha (não empilhava resultado)
- `recv(c)`: buffer vazio suspende a corrotina até um envio
- Emissores bloqueados por buffer cheio guardam o valor pendente (antes o
  valor era **descartado**)
- Exemplo executável: `exemplos/produtor_consumidor.fib` (produtor assíncrono
  envia 1..5, consumidor recebe os 5 e aguarda o produtor)
- Testes: `canal_simples_enva_e_recebe`, `produtor_consumidor_com_corrotina`
- **Limitações**: canais sempre síncronos (`canal_novo()` sem argumento de
  capacidade); `recv` é tipado como `Unit` pelo verificador de tipos (valor
  dinâmico em runtime); múltiplos produtores/consumidores simultâneos não são
  o cenário de teste

### Concatenação de strings (`+`) — **nova na v0.8.0**
- `"Olá, " + nome + "!"` funciona (antes: erro do type checker "Operadores
  aritméticos exigem tipos numéricos", apesar de a documentação usar)
- `string + número`/`booleano`/`char`/`null` converte o lado direito
- Testes: `tests/strings_integracao.rs` (3)

### Conversões e E/S
- `string_para_inteiro(s)` → `i64` (ou `Null` se inválida)
- `inteiro_para_string(n)` → `string`
- `ler_linha()` lê uma linha do stdin
- ⚠️ **Estas três funções funcionam na VM; o backend nativo ainda não gera
  chamadas explícitas a elas** (lacuna pré-existente, verificada em v0.17.0
  antes do registro genérico de built-ins da v0.17.1). A conversão implícita
  via concatenação (`"v=" + 7`) funciona nos dois backends.

### FFI C (`extern "C"`)
- VM: `dlopen`/`dlsym` em bibliotecas do sistema (3 testes em
  `ffi_integracao.rs`, incluindo `rand()` da libc)
- Nativo: ELF64 dinâmico com PLT/GOT (o FFI é o único motivo remanescente
  para o ELF não ser estático); exemplo `exemplos/ffi_c.fib`
- Exemplo de GUI com raylib: `exemplos/raylib_janela.fib` — programa FFI real,
  compilado com `fib build-native`; requer libraylib no sistema alvo

### Múltiplos arquivos / módulos e compilação incremental (v0.10.0)
- **Resolução real de arquivos**: `import util;`, `import utils.matematica;`,
  `import util as u;`, `from util import { soma as s };`, caminhos entre aspas.
- **Visibilidade `pub`**, namespace qualificado (`modulo::funcao(...)`),
  mangling determinístico por caminho relativo, conflitos e ciclos reportados.
- **Constantes literais `pub const`** inlinadas no importador (VM e nativo).
- **Cache incremental**: AST resolvida serializada em `.fib_cache/v1` + cache
  de artefatos por fingerprint do grafo; `--no-cache` força build limpo.
- **Arquitetura**: o carregador produz uma única AST achatada para o type
  checker, o compilador de bytecode e o gerador nativo — garantindo que VM e
  nativo compiluem exatamente o mesmo programa.
- **Exemplo executável**: `exemplos/modulos/main.fib`.
- **9 testes**: `tests/modulos_integracao.rs` (imports, alias, constantes,
  aninhamento, ciclos, visibilidade, conflitos, cache e conformidade VM/nativo).

## ⚠️ Parcial / não implementado (sem enrolação)

| Recurso | Status real |
|---------|-------------|
| `match`, arrays (`[...]`/`arr[i]`), structs (criação + campo), concatenação texto+número/bool/nulo | **Gerados no nativo desde a v0.11.0** (conformidade estrita) |
| `try/handle` e `?` em código nativo | **Gerados desde a v0.12.0** (unwinding em tempo de compilação; captura divisão por zero, OOB e `?` em nulo) |
| `async`/`await` em código nativo | **Gerados desde a v0.15.0** (escalonador de corotinas com troca de contexto manual, pilha de 256 KiB por corotina, futuros com rendezvous) |
| Canais em código nativo | **Gerados desde a v0.15.0** (`canal_novo`/`send`/`recv`: rendezvous + buffer com crescimento; `recv` suspende a corotina) |
| Dispatch de traits (`impl`) em código nativo | **Gerado desde a v0.14.0**: métodos viram funções `"Tipo.metodo"`, despacho estático pelo tipo do receptor (sem subtipagem na linguagem) |
| `array_tamanho`/`array_empurrar`, structs/arrays como parâmetro/retorno | **Gerados no nativo desde a v0.13.0** (conformidade estrita) |
| Concatenação de float no nativo | **Gerada desde a v0.14.0** (`_float_para_string`: arredonda 10 casas + trim, como `formatar_float` da VM) |
| `time::agora(): i64` | **Implementado desde a v0.18.0** — primeiro built-in com namespace (`time::agora` na tabela genérica; `modulos.rs` resolve `time::agora` → built-in, sem alterar imports de usuário). VM: `SystemTime`; nativo: `gettimeofday` (syscall 96 no Linux/ELF freestanding; libSystem via PLT no macOS). Conformidade via invariantes (valor absoluto difere entre execuções) |
| `fs::ler_arquivo`/`fs::escrever_arquivo`/`fs::existe` | **Implementados na VM desde a v0.19.0** (Fase 2, `std::fs`): falha de I/O = erro de execução capturável com `try/handle`; `fs::existe` nunca falha. **Nativo**: erro de compilação claro apontando para a VM (`fib run`) — sem conformidade estrita para estes built-ins |
| Paralelismo real (`spawn`/`join`) | **Implementado na VM desde a v0.23.0** e **no nativo desde a v0.24.0**: isolates = threads do SO (VM: thread + instância própria de VM; nativo: `clone` no ELF / `pthread_create` no Mach-O, pilha de 1 MiB) — modelo Erlang/Web Workers. Canais atravessam isolates nos dois (VM: `Arc<Mutex>` + `Condvar`; nativo: buffer compartilhado sob spinlock, `recv` em polling com `nanosleep`); erro dentro do isolate vira erro capturável no `join` ("isolate: \<msg\>"); spawn aninhado funciona; conformidade estrita: 5 testes (escalar, canal entre isolates, erro capturado, aninhado, múltiplos). **Join tipado (v0.25.0)**: handle rastreado (`let h = spawn f(...)` ou `join(spawn f())`) faz `join(h)` devolver o resultado com o tipo de retorno de `f` nos dois backends (aritmética e impressão com o tipo certo — bool/char/float/string; +5 testes estritos); handle não rastreado cai no dinâmico (VM)/Inteiro (nativo); retorno do alvo: escalar (inteiro/bool/char/f64), string ou Unit (struct/array dão erro claro no nativo); argumentos: escalares/texto/ponteiros (canais) — máx. 6 inteiros/ponteiro + 8 flutuantes; **closures portáveis desde a v0.28.0** (VM: func_idx no chunk clonado + capturas `Arc<Mutex>`; nativo: heap compartilhado). **Corrotinas dentro de isolate (v0.26.0)**: cada isolate tem o PRÓPRIO escalonador (nativo: estado por bloco em r15 — filas/futuros/contextos; VM: instância própria já desde a v0.23.0); fire-and-forget é drenado antes do isolate concluir; rendezvous de canal só entre corrotinas do MESMO escalonador (`esperando_sched`), entre escalonadores só bufferiza (+3 testes estritos). **Pool de corrotinas paralelas no nativo (v0.30.0)**: corrotinas de nível main desenfileiram de uma fila global (anel de 4096 slots + spinlock) — worker 0 é a própria main thread (wait-loop) e 3 workers extras (`clone` com `CLONE_THREAD` no ELF / `pthread_create` no Mach-O, pilha de 64 KiB) as executam em paralelo; tabela de futuros do main global (spinlock `F_LOCK`; `done`+aguardador sob o mesmo lock — sem lost wakeup); wakes de `main_coro` por slot dedicado `WAKE` (consumido com `lock xchg` a 0 pelo wait-loop — o contexto da main só retoma na thread do main); corrotinas vivas do pool atômicas (`P_VIVAS`) + `DRAIN` (fim do programa entrega o controle à main quando fila vazia e sem tarefa viva); quadro da corotina 224 B (`loop_ctx@216`) e r12 sentinela; VM segue cooperativa (determinística). Correções no caminho: WAKE envenenado (SEGV), vazamento de `F_LOCK` no await "já concluído" (deadlock com workers), escritas selvagens em `P_TAM`, polaridade do `enfileirar`, vazamento de 8 B/iteração nos laços. Contrato Go: células mutáveis compartilhadas entre corrotinas paralelas são responsabilidade do programador (canais/futuros para comunicação segura). +4 testes estritos (somas, await encadeado, canal ordem-FIFO, estresse 16 tarefas) |
| `time::dormir(ms)` (coroutine-aware) | **Aguardando definição de semântica** — dormir dentro de `async` deve suspender a corrotina (não bloquear a thread); requer deadlines no escalonador. A decidir antes de implementar |
| `dormir(ms)`/sleep | **Implementado desde a v0.16.0** (VM: `thread::sleep`; nativo: `nanosleep` com `timespec` em slots do frame; pausa o programa inteiro — modelo cooperativo) |
| Heap nativo sem libc | **Desde a v0.17.0**: Linux usa bump allocator sobre `mmap` (64 MiB, sem `free`/GC — laços que alocam muito podem esgotá-lo, abortando com "fib: heap esgotado"); macOS delega para `malloc`/`calloc` do libSystem |
| `Chan<T>::new()` e blocos `async {}` | **Não existem** — sintaxe antiga removida da guia (v0.8.0) |
| Captura de erros entre frames | **Implementado desde a v0.20.0** (unwinding): erro em função chamada dentro de `try` é capturado pelo handler do frame chamador (o mais próximo vence). VM: desempilha frames e propaga ao chamador (campo `chamador` no `Frame` — corrotinas suspensas ficam intercaladas na pilha, então o chamador não pode ser inferido do topo). Nativo: `_fib_error` percorre a cadeia de `rbp` consultando o registro global de blocos `try` (`__registro_tries`, endereços absolutos via fixups). **Corrotinas são fronteiras**: erro não capturado dentro de corrotina é erro do programa (exit 1). Conformidade estrita: 6 testes novos (captura aninhada, handler mais próximo, erro não capturado, corrotina) |
| GC mark-and-sweep | Integrado na v0.9.1: `gc_objetos` registra valores complexos para rastreamento; coleta automática a cada N iterações; valores gerenciados por posse/`Rc` do Rust sem ciclos de referência. `gc.rs` é heap experimental standalone |
| Traits/generics | Sintaxe aceita pelo parser; `impl Trait for Tipo` verificado, generics não verificados |
| Closures/upvalues | **Implementadas na VM desde a v0.21.0**: lambdas `fn(params): tipo { ... }` com captura **por referência** (células compartilhadas — `Rc<RefCell>`; dois closures sobre a mesma variável compartilham estado; a closure sobrevive ao frame criador). Tipos de função `fn(...): ...` em parâmetros/retornos; re-exporto em lambdas aninhadas; sombra; erro capturado por `try/handle`. Opcodes `CriarFechamento`/`ChamarFechamento`/`Celular` (o `FecharUpvalue` antigo foi removido — a célula já vive no heap). **Nativo desde a v0.22.0**: closure = ponteiro para `{código, env}` no heap (`_fib_alloc`); captura = célula de 8 bytes compartilhada; env = `{n, célula...}`; chamada indireta com env em r10; corpo emitido de forma diferida. **v0.27.0 — chamadas completas nos dois backends**: imediata (`(fn(){...})()`), por índice/expressão (`fs[0]()`), por campo de struct (`let c = p.f; c()` — structs aceitam campos `fn(...)`) e **recursão via closure** (auto-referência: a variável é pré-registrada como célula antes do inicializador; requer tipo de retorno anotado — sem ele o tipo é Unit e a aritmética da autochamada falha; o scanner de capturas passa a tratar o callee de chamada como livre candidato). Conformidade estrita VM/nativo: 12 testes (contador, fábrica, ordem superior, aninhamento, erro capturado, float, `while` mutável + imediata, índice, campo, recursiva, recursiva com captura). **v0.28.0**: inferência de retorno sem anotação (type checker: pontos fixos por candidato com rigidez; nativo: espelho sintático de categoria — corrige a divergência pré-existente de closures sem anotação, que imprimiam o valor na VM e `()` no nativo); `p.f()` estilo método para campos closure (VM: fallback do `ChamarMetodo`; nativo: campo + chamada indireta); **closures atravessam `spawn`** (VM: `func_idx` no chunk clonado + capturas `Arc<Mutex>`; nativo: heap compartilhado) — +6 testes estritos (inferida int/bool/float, recursiva inferida, campo-método, via spawn). **v0.29.0 — closures `async`**: `async fn(...)` como expressão — a chamada cria corrotina + futuro (`await` desempacota), fire-and-forget drenado; VM: dispatch em runtime no `ChamarFechamento` (flag no `CriarFechamento`); nativo: rastreamento estático (`VarLocal.closure_async`) + env no frame da corrotina (trampolim restaura r10) + categorias de retorno no `await` — +6 testes estritos (await, fire-and-forget, captura, inferida, corrotina, múltipla). Limitação: closure async sem rastreamento estático cai no caminho síncrono no nativo (documentado) |
| JIT | Inexistente |

### Conformidade VM × Nativo verificada por execução real (v0.10.1)

A suíte `tests/conformidade_integracao.rs` agora **executa o binário nativo**
e compara stdout **e** código de saída com a VM — antes bastava compilar.
Isso expôs e corrigiu defeitos reais do backend macOS:

- Mach-O inválido (`__PAGEZERO` ausente, `LC_UNIXTHREAD` mal formado,
  `LC_ID_DYLINKER` no lugar de `LC_LOAD_DYLINKER`, `cpusubtype` errado,
  `__TEXT` sem o cabeçalho no offset 0) → binários eram mortos pelo kernel.
- Sem enlace dinâmico: `syscall` direta é bloqueada (SIGSYS) fora de binário
  assinado; as rotinas de impressão agora chamam `write`/`exit` do libSystem
  via stubs PLT e opcodes de bind do dyld.
- Fixups de chamada/string não eram aplicados no Mach-O (deslocamento zero).
- `SYS_write` no macOS é `4`, não `1`.
- `_print_float` reimpresso para casar com a formatação limpa da VM
  (`0.1+0.2` → `0.3`, `2.0` → `2`).
- Concatenação de strings implementada no nativo (`_str_concat` + `_fib_alloc`).

**Limitações conhecidas do nativo (mantidas honestamente):**

- Concatenação texto + valor não-texto (ex `"n=" + 5`) ainda não é gerada no
  nativo; o compilador reporta erro claro em vez de divergir da VM.
- Recursos ainda não gerados no nativo: `match`, arrays, structs,
  `try/handle`, `?`, canais, `async/await`, dispatch de traits.
- Execução do binário nativo não é possível em sandbox que bloqueie `exec`
  de Mach-O recém-gerado; nesses ambientes a suíte falha de forma explícita
  (em vez de passar em falso).

## 🧠 Gerenciamento de memória (auditoria v0.8.1)

Estado real, sem mito de "precisa de GC" e sem vazamento silencioso:

- **Valores (strings, arrays, structs): sem vazamento por design.** A VM guarda
  texto em `Rc<String>` e containers por posse (`Vec<Valor>`, `HashMap<String,
  Valor>`). O Rust libera cada valor quando o último dono morre; como os
  containers não guardam referências cruzadas, **ciclos de referência são
  impossíveis** — o cenário clássico que exige GC tracing não existe aqui.
- **Registros da VM (`canais`/`futuros`): limpeza mark-and-sweep desde v0.8.1.**
  Esses mapas cresceriam sem limite em laços longos (`canal_novo()`/`async fn`
  em loop). A `VM::limpar_registros()` marca a partir das raízes (pilha, locais
  de todos os frames, globais, buffers, valores de futuros) e remove entradas
  inalcançáveis — canais só saem vazios e sem espera bloqueada; futuros só saem
  concluídos. Gatilho amortizado a cada 512 entradas.
- **`runtime.rs` foi removido na v0.8.1** (era código morto: nenhum módulo o
  usava, e o comentário "GC tracing será implementado" descrevia uma
  arquitetura que a VM não segue).
- **`gc.rs` (heap mark-and-sweep generacional) segue desacoplado da VM** — é um
  módulo experimental autocontido com testes próprios, documentado como tal.
- **Verificado por testes** (`vm::testes_memoria`, 4 testes): laços de 2000
  canais/2000 corrotinas mantêm os registros limitados; canais/futuros vivos
  atravessam as limpezas sem serem coletados por engano. Programa-peso de
  smoke: 5000 iterações com canal + corrotina em ~1.6 MB de RSS.

## 📊 Resumo de testes (v0.30.1)

**Total: 181 testes automatizados, todos passando** (`cargo test --release`). A v0.30.1 corrigiu um bug de hot loop da VM (`FIB_DEBUG_VM` lido a cada opcode via `getenv` — 65% do tempo): laço de 10M iterações foi de 18,26 s para 3,69 s (5x) e o benchmark de corrotinas de 96,5 s para 7,34 s (13x), sem mudança de comportamento. **Nota honesta**: para cálculo pesado o caminho é o compilador nativo (~370x mais rápido que a VM); a VM é a referência semântica/portável, não o alvo de performance.

| Arquivo | Testes | Cobertura |
|---------|--------|-----------|
| unitários (`src/*.rs`) | 21 | gc (3), formatter (2), package_manager (1), memória da VM (8), paralelismo da VM (1 — `Valor: Send`), tabela de built-ins (6, v0.17.1: unicidade de nomes/ids, aridade, ids estáveis) |
| `conformidade_integracao.rs` | 72 | 72 conformidade estrita VM/nativo — TODOS executam o binário e comparam stdout + código de saída (spawn/join e canal entre isolates desde a v0.24.0; join tipado — bool/char/float/string/aritmética — desde a v0.25.0; corrotinas dentro de isolate desde a v0.26.0; closures completas — imediata/índice/campo/recursiva — desde a v0.27.0; inferência de retorno, campo-método e closure via spawn desde a v0.28.0; closures async desde a v0.29.0; pool paralelo — somas determinísticas, await encadeado, canal ordem-FIFO e estresse — desde a v0.30.0) |
| `ffi_integracao.rs` | 3 | dlopen/dlsym, rand() |
| `floats_integracao.rs` | 6 | aritmética, promoção, formatação limpa |
| `arrays_structs_integracao.rs` | 7 | arrays, structs, acesso a campos |
| `match_try_integracao.rs` | 7 | match (4), try/handle básico (3) |
| `concorrencia_integracao.rs` | 14 | captura real de erros (5), `?` (2 — incluindo entre frames), break/continue (3), async/await (2), canais (2) |
| `strings_integracao.rs` | 3 | concatenação de strings com `+` (nova na v0.8.0) |
| `traits_integracao.rs` | 4 | traits + impl + `self` + dispatch em runtime (nova na v0.9.0) |
| `testes_memoria` (vm) | 4 | pressão de memória do GC: arrays/structs em laço longo (v0.9.1) |
| `modulos_integracao.rs` | 9 | imports, alias, visibilidade, ciclos, constantes, cache incremental, conformidade VM/nativo (v0.10.0) |
| `paralelismo_integracao.rs` | 14 | spawn/join na VM: escalar, texto, canal entre isolates, erro capturável, múltiplos isolates, aninhado, join inválido, cache incremental (v0.23.0) + nativo: spawn/join executa, canal entre isolates (v0.24.0) + retorno flutuante executa (join tipado) e struct dá erro claro (v0.25.0) + closures atravessam spawn nos dois backends (v0.28.0 — substitui os antigos testes de "não portável") |
| `closures_integracao.rs` | 14 | lambdas na VM: contador compartilhado, fábrica (sobrevive ao frame), ordem superior, captura de parâmetro, aninhamento/re-exporto, sombra, laço, erro capturado, erro claro do nativo, cache incremental (v0.21.0) |
| `fs_integracao.rs` | 7 | `fs::ler_arquivo`/`escrever_arquivo`/`existe` na VM: round-trip, sobrescrita, existe, erros capturáveis e erro claro do nativo (v0.19.0) |

## 🔧 Compilação nativa

- **Linux x86_64** (ELF64): **estático freestanding desde a v0.17.0** — `_start`
  próprio, syscalls diretas (`write`/`exit`/`read`/`nanosleep`/`mmap`), heap bump
  sobre `mmap` (`_fib_alloc`/`_fib_calloc`); sem libc, sem PLT, sem PT_INTERP/
  PT_DYNAMIC (validado por parser de ELF + desmontagem `llvm-objdump`; execução
  não testada no sandbox de desenvolvimento). Com `extern "C"` o ELF volta a ser
  dinâmico (`libc.so.6`), pois o FFI exige símbolos externos
- **macOS x86_64** (Mach-O): **executa de verdade desde a v0.10.1** — a suíte de
  conformidade executa o binário e compara stdout **e** código de saída com a VM
  (funções, controle, aritmética, float, strings, módulos). Enlace dinâmico real
  com libSystem (`write`/`exit`/`nanosleep`/`malloc`/`calloc`) via stubs PLT e
  opcodes de bind do dyld — no macOS syscalls diretas são bloqueadas (SIGSYS),
  então `_fib_alloc`/`_fib_calloc` delegam para `malloc`/`calloc` do libSystem.
- **Windows x86_64** (PE32+): build via cargo-zigbuild; imports ainda não
  implementados (tabela de imports zerada), então I/O compila mas não executa em
  Windows real, e heap (arrays/structs/concatenação/async) recebe **erro de
  compilação claro** desde a v0.17.0
- `break`/`continue` também são gerados em nativo (rótulos de laço)
- Formatação de float e concatenação de strings idênticas à VM (texto+texto e
  texto+número/bool/nulo)
- **Desde a v0.11.0** o nativo também gera `match`, arrays (`[...]`/`arr[i]`),
  structs (criação + acesso a campo) — todos com conformidade estrita
- **Desde a v0.12.0** o nativo gera `try/handle` e `?` (unwinding em tempo de
  compilação, captura divisão por zero/OOB/nulo); erro não capturado encerra
  com mensagem no stderr e código 1
- **Desde a v0.13.0** o nativo gera `array_tamanho`/`array_empurrar` (este
  último com semântica de valor, como na VM) e structs/arrays (`Vec<T>`) como
  parâmetro/retorno
- **Desde a v0.14.0** o nativo gera dispatch de traits/`impl`
  (`obj.metodo(args)` — métodos viram funções `"Tipo.metodo"`, despacho
  estático), campos float em structs e concatenação de float
- **Desde a v0.24.0** o nativo tem **paralelismo real**: `spawn nome(args)`
  cria um isolate (thread do SO — `clone` com pilha de 1 MiB mmap no ELF;
  `pthread_create` no Mach-O); o handle é o ponteiro do contexto do isolate
  (Inteiro — nunca impresso em testes). `join(h)` faz polling do status
  (`nanosleep` de 100µs), recolhe a thread (`wait4`/`pthread_join`) e
  devolve o resultado; erro dentro do isolate é gravado no contexto pelo
  `_fib_error` (quadro de entrada com valor mágico `MAGIC_ISO` na cadeia de
  `rbp`) e relançado no join como erro capturável ("isolate: \<msg\>").
  Canais entre isolates: buffer compartilhado sob **spinlock global**
  (`lock xchg`), heap com bump **atômico** (`lock cmpxchg` — isolates
  alocam sem lock). Limitações (do período): args máx. 6
  inteiros/ponteiro + 8 flutuantes; closures não portáveis (v0.28.0:
  portáveis); pilhas de isolate não são devolvidas
  ao término (leak documentado); join com handle inválido é UB (sem guarda);
  runtime Linux não verificado em sandbox (clone/mmap validados por
  desmontagem)
- **Desde a v0.25.0** o join é **tipado** no nativo: handle rastreado
  (`let h = spawn f(...)` ou `join(spawn f())`) faz `join(h)` devolver o
  resultado com a categoria de retorno do alvo (flutuante volta em `xmm0`);
  retorno do alvo pode ser escalar (inteiro/bool/char/f64), string ou Unit
  (struct/array dão erro claro). Detecção de "estou num isolate" migrada
  para **r15** (base do estado de escalonamento) — v0.26.0
- **Desde a v0.26.0** **corrotinas dentro de isolates**: cada isolate tem o
  PRÓPRIO escalonador — r15 guarda a base do estado (BSS do main; bloco
  calloc de ~34 KiB por isolate em `ctx+192`, carregado pelo stub de
  entrada); as rotinas do escalonador acessam estado por `[r15 + offset]`;
  r15 é semeado nos contextos do agendador/das corrotinas (ctx[40], já
  salvo/restaurado na troca de contexto); a main inicializa r15 na entrada
  (LC_MAIN do Mach-O salta direto para `main`). O corpo do isolate drena as
  corrotinas fire-and-forget antes de concluir. Canais: `esperando_sched`
  no canal — rendezvous só com receptor do MESMO escalonador (mesma
  thread); entre escalonadores só bufferiza; `recv` com corrotina local na
  fila suspende (CSP), também dentro de isolates. Correções na VM:
  disciplina de pilha do `RetornarFuncao` (Unidade empilhada em retornos
  Unit — fn/método/closure, explícito e implícito) e corrotina sem
  aguardador não deixa valor na pilha (join devolve o retorno do alvo)
- **Desde a v0.22.0** closures também no **nativo**: objeto `{código, env}`
  no heap, células de captura compartilhadas, chamada indireta (`call *rax`
  com env em r10), corpo diferido (rótulo `<fechamento_N>`), promoção de
  parâmetros/lets a célula na entrada/declaração
- **Desde a v0.27.0** closures completas no **nativo** (e na VM): chamada
  imediata (`(fn(){...})()`) e por expressão/índice (`fs[0]()` — resultado
  Inteiro como fallback; literal de closure usa a anotação), campos
  `fn(...)` em structs (`let c = p.f; c()` — `structs_closures` registra a
  categoria de retorno) e **recursão via closure** (a variável é
  pré-registrada como célula antes do inicializador — o corpo diferido
  captura a si mesma). O scanner de capturas (`capturas.rs`) passou a
  tratar o callee de uma chamada como nome livre CANDIDATO (funções
  nomeadas/built-ins são filtradas pela promoção e pela resolução de
  captura)
- **Desde a v0.28.0** inferência de retorno em closures **sem anotação**
  (nativo: espelho sintático de categoria — `inferir_categoria_retorno` —
  que alimenta os sítios de chamada e o `cat_retorno` do corpo diferido;
  corrige a divergência pré-existente em que closures sem anotação
  imprimiam `()` no nativo e retorno flutuante sem anotação falhava a
  conferência); `p.f()` estilo método para campos closure (fallback do
  `ChamarMetodo` na VM; campo + chamada indireta no nativo); **closures
  atravessam `spawn`** nos dois backends (VM: `(func_idx, capturas
  Arc<Mutex>)` — o isolate clona o chunk; nativo: heap compartilhado).
- **Desde a v0.29.0** closures **async** nos dois backends: `async
  fn(...)` como expressão (parser + `Fechamento.assincrono` +
  serialização); VM: `ChamarFechamento` despacha em runtime (futuro +
  corrotina enfileirada); nativo: rastreamento estático
  (`VarLocal.closure_async`) + `G_FN_ENV` + env@208 no frame da corrotina
  (trampolim restaura r10) + categoria de retorno no `await`. Corrige no
  caminho: `nova_corotina` devolvia o env no lugar do id do futuro (segundo
  `await` lia a future errada; capturas causavam segfault). Limitação:
  closure async sem rastreamento estático cai no caminho síncrono no
  nativo
- **Desde a v0.30.0** o nativo tem **pool de corrotinas paralelas**:
  corrotinas de nível main desenfileiram de uma fila global (anel de 4096
  slots + spinlock `P_LOCK`) — worker 0 é a própria main thread (wait-loop
  no ctx do agendador) e 3 workers extras (`clone` com `CLONE_THREAD` —
  threads do mesmo grupo, encerradas pelo `exit_group` do `_start`/`exit()`
  — no ELF; `pthread_create` no Mach-O; pilha de 64 KiB cada). A tabela de
  futuros do main vira global: conclusões sob spinlock `F_LOCK` no
  trampolim; `await` confere `done` sob o mesmo lock (sem lost wakeup) e o
  caminho "já concluído" solta o lock antes de ler. Wakes de `main_coro`
  (futuro concluído / rendezvous de canal) vão para o slot dedicado `WAKE`
  (consumido pelo wait-loop com `lock xchg` a 0 — o contexto da main só
  retoma na thread do main); demais receptoras são enfileiradas (pool ou
  fila local, conforme r15). Corrotinas vivas do pool atômicas (`P_VIVAS`)
  + flag `DRAIN`: com fila vazia e sem tarefa viva, o wait-loop devolve o
  controle à main (`aguardar_todas`/dreno do fim do programa concluem).
  Quadro da corotina: 224 B (`loop_ctx@216` — o trampolim devolve o
  controle ao loop que desenfileirou); **r12 sentinela** (0 = main/alvo de
  isolate; quadro da corotina nas corrotinas — callee-saved, atravessa as
  trocas). Corrotinas dentro de isolates NÃO mudaram (escalonador local
  r15). A VM segue cooperativa. Correções no caminho: WAKE envenenado
  (consumo com xchg valendo 1 — SEGV na iteração seguinte), vazamento de
  `F_LOCK` no await "já concluído" (deadlock com workers), escritas
  selvagens em `P_TAM`, polaridade invertida do `enfileirar`, vazamento de
  8 B/iteração nos laços do escalonador. Limitações: workers fixos (3 —
  sem detecção de núcleos); pilhas de corotina (256 KiB) nunca devolvidas
  ao heap (stress ~100-200 tarefas em 64 MiB); `print` de tarefas
  paralelas entrelaça (testes estritos usam padrões determinísticos);
  células mutáveis compartilhadas entre corrotinas paralelas são
  responsabilidade do programador (modelo Go); ELF com workers validado
  por desmontagem (sem Linux no sandbox de desenvolvimento)
- **Desde a v0.20.0** a captura de erros **atravessa frames** nos dois
  backends (unwinding): VM desempilha frames até o handler (campo `chamador`
  no frame; corrotinas são fronteiras); nativo usa `_fib_error` (cadeia de
  `rbp` + registro global de blocos `try` no fim do código) e o trampolim de
  corrotina encerra a cadeia com `rbp = 0`. `_fib_abort` passou a ser sempre
  emitido (alvo final do unwinding sem handler)
- **Desde a v0.19.0** o nativo dá **erro de compilação claro** para built-ins
  ainda não suportados (`ler_linha`, `string_para_inteiro`,
  `inteiro_para_string`, `fs::*`) — "disponível apenas na VM" — em vez de
  "função não declarada"
- **Desde a v0.17.0** o heap nativo é interno (`_fib_alloc`/`_fib_calloc`):
  Linux usa bump allocator sobre `mmap` (freestanding); macOS delega para
  libSystem. Nenhum programa sem FFI precisa mais de libc no Linux
- **Desde a v0.15.0** o nativo gera `async`/`await` e canais CSP — escalonador
  de corotinas com troca de contexto manual, futuros com rendezvous e canais
  com buffer crescente; TODOS os 24 testes de conformidade executam o binário
  nativo e comparam stdout e código de saída com a VM

## 📝 Metodologia da auditoria

Cada recurso desta lista foi verificado com:
1. Teste automatizado em `tests/` (executa `fib run` e compara saída), ou
2. Programa em `exemplos/` executado manualmente, ou
3. Inspeção do código + teste de regressão.

Itens que não passaram nessa verificação estão na tabela "Parcial / não
implementado" — nada além disso é anunciado.
