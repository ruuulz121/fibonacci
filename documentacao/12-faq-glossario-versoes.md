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

Versão atual: **0.30.1** (pré-lançamento, API instável).

## 12.4 Changelog

### v0.30.1 (atual) — VM 5x mais rápida em cálculo (bug de hot loop)

- **Bug corrigido**: a flag de debug `FIB_DEBUG_VM` era verificada com
  `std::env::var` **a cada opcode** do loop de dispatch da VM — cada chamada
  fazia `getenv` sob lock global + varredura do environ. Num laço de 10M
  iterações (~60M opcodes), isso consumia **65% do tempo total** (perfilado
  com `sample`). A leitura agora acontece **uma vez**, antes do laço — o
  trace (`FIB_DEBUG_VM=1 fib run ...`) continua idêntico.
- **Números** (mesmos resultados, 181 testes verdes): laço de 10M iterações
  **18,26 s → 3,69 s** (5x); benchmark de corrotinas (4×5M iterações)
  **96,5 s → 7,34 s** (13x — o caminho de corrotinas se beneficiou mais, pois o
  overhead por opcode pesa mais nele).
- **Nota honesta de performance**: para cálculo pesado o caminho é o
  **compilador nativo** — no laço de 10M, o nativo executa em **0,01 s**
  (~370x mais rápido que a VM corrigida; ~700x no benchmark de corrotinas).
  A VM é a referência **semântica/portável** (determinística, roda em
  qualquer plataforma com Rust), não o alvo de performance. Otimizações
  internas da VM (ex.: fast path de aritmética) seguem no horizonte, mas
  nenhum interpretador alcança código compilado — workload pesado ⇒
  `fib build-native`.

### v0.30.0 — pool de corrotinas paralelas no nativo

- **Corrotinas de nível main rodam em PARALELO no backend nativo**: um pool
  com fila global (anel de 4096 slots + spinlock) — o **worker 0 é a própria
  main thread** (wait-loop no contexto do agendador) e **3 workers extras**
  (`clone` com `CLONE_THREAD` no ELF; `pthread_create` no Mach-O; pilha de
  64 KiB cada) desenfileiram e executam corotinas em núcleos distintos.
  Corrotinas fire-and-forget progridem **enquanto a main continua o corpo**.
- **Tabela de futuros do main vira global** (compartilhada por todas as
  threads): conclusization sob spinlock `F_LOCK` no trampolim; o `await`
  confere `done` sob o mesmo lock (sem lost wakeup).
- **Wakes do fluxo principal por slot dedicado (`WAKE`)**: o contexto salvo
  da main (`main_coro`) só pode retomar na thread do main (o exit dela é do
  processo) — trampolim e rendezvous de canal gravam o wake de `main_coro`
  no slot `WAKE`, que o wait-loop (worker 0) consome com `lock xchg` a 0.
- **Corrotinas dentro de isolates não mudaram**: continuam no escalonador
  local do bloco (r15) — isolates seguem sendo a unidade de paralelismo de
  núcleo; o pool é paralelismo de tarefas dentro de cada escalonador de
  nível main.
- **Mecânica interna**: quadro da corotina cresce para 224 bytes
  (`loop_ctx@216` — o trampolim devolve o controle ao loop que
  desenfileirou: wait-loop do main, worker ou agendador do isolate);
  **r12 vira sentinela** ("não sou corotina": 0 na main/alvo de isolate,
  quadro da corotina nas corrotinas — callee-saved, atravessa as trocas);
  contador de corotinas vivas do pool atômico (`P_VIVAS`) + flag `DRAIN`
  (o wait-loop devolve o controle à main quando a fila esvazia e não resta
  tarefa viva); `exit()`/fim da main usam `exit_group` no ELF quando há
  pool (encerra as threads workers junto).
- **Correções achadas no caminho** (todas cobertas pela suíte): WAKE
  envenenado (consumo com `xchg` valendo 1 — o spinlock idiom — deixava o
  slot com 1 e a próxima iteração tratava 1 como ponteiro de quadro →
  SEGV); vazamento de `F_LOCK` no caminho "futuro já concluído" do `await`
  (com workers, um `await` de futuro pronto segurava o lock para sempre →
  deadlock com spins de todas as threads); escritas selvagens em `P_TAM`
  (store em `[valor]` em vez de `[endereço]`); polaridade invertida no
  ramal pool/fila-local do `enfileirar`; vazamento de 8 bytes por iteração
  nos laços do escalonador (slot do endereço de retorno).
- **Contrato de corrida (modelo Go)**: corrotinas paralelas que compartilham
  células mutáveis são responsabilidade do programador; comunicação segura
  por canais/futuros. A **VM segue cooperativa** (determinística) — os
  testes estritos de paralelismo usam padrões determinísticos (somas
  independentes de ordem, cadeias de `await`, canal FIFO de produtor único).
- **Prova de paralelismo**: 4 tarefas de 5M iterações — VM: 96,5 s;
  nativo: 0,02 s real / 0,07 s usuário (4 threads).
- **Testes**: +4 estritos (`paralelo_pool_soma`, `paralelo_pool_await_encadeado`,
  `paralelo_pool_canal_ordem`, `paralelo_pool_estresse` — 16 tarefas) →
  **72 estritos, 181 testes**.

### v0.29.0 — closures async

- **`async fn(...)` como expressão** (nos dois backends): a chamada cria
  corrotina + futuro (o `await` desempacota o valor), como numa `async fn`
  nomeada; fire-and-forget é drenado pelo escalonador. Sintaxe:
  `let f = async fn(x: i32): i32 { return x * 2; }; let r = await f(21);`
  - **VM**: `CriarFechamento` carrega a flag async; `ChamarFechamento`
    despacha em runtime (async → futuro + corrotina enfileirada +
    `Valor::Futuro` na pilha — funciona também para closures que fluem por
    variáveis/parâmetros).
  - **Nativo**: rastreamento estático (`VarLocal.closure_async` — literal,
    propagação em `let h2 = h` e `h = async fn`); a chamada passa por
    `_fib_nova_corotina` com código/env do objeto closure (`G_FN_PEND`/
    `G_FN_ENV` — novos globais); o frame da corrotina ganha env@208 (216
    bytes) e o trampolim restaura r10 (o corpo da closure lê o env de lá);
    `emitir_await` e o `futuro_cat` da declaração conhecem a categoria de
    retorno da closure (bool/char/float/string imprimem com o tipo certo).
  - **Parser/AST**: `async fn(params): tipo { corpo }` em posição de
    expressão; `Fechamento.assincrono` + serialização (tag 24 + flag).
- **Correções no nativo** (descobertas pelos testes da fase):
  `nova_corotina` devolvia o ENV no lugar do id do futuro (a inserção do
  env sobrescrevia rcx antes da preservação do id — o segundo `await` lia a
  future 0; com capturas, `await(ponteiro_env)` causava segfault);
  closures async sem anotação com retorno float/bool (inferência de
  categoria + `cat_retorno` do corpo).
- **Limitações** (documentadas): closure async que flui por
  parâmetro/expressão (sem rastreamento estático) cai no caminho síncrono
  no nativo (o corpo roda na hora); no `spawn`, o nativo chama a closure
  async de forma síncrona no isolate (a VM despacha em runtime — funciona).
- Testes: conformidade estrita ampliada para **68** (6 novos:
  `closure_async_await`, `closure_async_fire_and_forget`,
  `closure_async_captura`, `closure_async_inferida`,
  `closure_async_corrotina`, `closure_async_multipla`). **177 testes** no
  total.

### v0.28.0 (entregue) — inferência de retorno, campo-método e closures portáveis

- **Inferência de retorno em closures sem anotação** (nos dois backends):
  `let f = fn(n) { ... return f(n-1) + 1; }` funciona SEM anotação — o type
  checker roda **pontos fixos por candidato** (i32 → i64 → f64 → bool →
  char → string; o primeiro que faz o corpo passar com a rigidez de retorno
  ligada vence; sem rigidez o primeiro candidato sempre passaria). O nativo
  espelha com **inferência sintática de categoria** (literais, operadores
  com promoção, parâmetros do próprio lambda, capturas rastreadas, chamadas
  anotadas; autochamada = Inteiro conservador) — os sítios de chamada e
  impressão precisam da categoria (a VM é dinâmica). Corrige também uma
  divergência pré-existente: closures sem anotação com retorno imprimiam o
  valor na VM e `()` no nativo; e retorno flutuante sem anotação falhava a
  conferência do corpo no nativo. Corpos ambíguos (mistos) pedem anotação.
- **`p.f()` estilo método para campos closure** (nos dois backends): structs
  aceitam campos `fn(...)` chamados com sintaxe de método — `p.f()` despacha
  para o valor do campo (VM: fallback do `ChamarMetodo` em runtime — campo →
  closure; nativo: campo + chamada indireta; type checker: campo `fn(...)`
  do struct quando não há impl). Sem `self`.
- **Closures atravessam `spawn`** (nos dois backends): o argumento é
  portável — na VM o valor é `(func_idx, capturas Arc<Mutex>)` (o isolate
  clona o chunk; células compartilhadas com segurança entre threads); no
  nativo, o objeto `{código, env}` no heap compartilhado (qword na lane de
  inteiros). Células soltas/futuros seguem no isolate de origem (erro
  claro). O teste antigo "closure não portável" virou teste de sucesso.
- **Correção no nativo**: corpo de closure sem anotação usava `Unit` como
  retorno na conferência do `return` — retorno flutuante sem anotação falhava
  ("return com tipo incompatível"); a inferência alimenta o `cat_retorno`.
- Testes: conformidade estrita ampliada para **62** (6 novos:
  `closure_inferida_int`, `closure_inferida_bool`, `closure_inferida_float`,
  `closure_recursiva_inferida`, `closure_metodo_campo`,
  `closure_atravessa_spawn`). **171 testes** no total.
- Ainda fora (documentado): closures `async` (extensão de linguagem —
  parser/AST/serialização); aritmética mista int×float no nativo (limitação
  pré-existente — a VM promove).

### v0.27.0 (entregue) — closures completas nos dois backends

- **Chamadas de closure completas** (VM e nativo): por variável (já
  existia), **imediata** (`(fn(): i32 { return 1; })()`), **por
  índice/expressão** (`fs[0]()`) e **por campo de struct** (`let c = p.f;
  c()` — structs agora aceitam campos `fn(...)`: o layout registra a
  categoria de retorno da closure em `structs_closures`, e
  `info_closure_de_valor` propaga `eh_closure`/`closure_ret` para a
  chamada indireta).
- **Recursão via closure** (nos dois backends): `let f = fn(n: i32): i32 {
  ... f(n-1) ... }` funciona — a variável é **pré-registrada como célula
  antes do inicializador** (VM: `Celular` antecipado; nativo: célula
  alocada + `VarLocal` registrado), então a closure captura a si mesma por
  referência e o write-through preenche a célula depois. **Requer tipo de
  retorno anotado**: sem anotação o tipo pré-registrado é Unit e a
  aritmética sobre a autochamada falha (o type checker pré-registra o alvo
  em `let`/`= fn(...)` antes de verificar o corpo).
- **Scanner de capturas** (`capturas.rs`): o callee de uma chamada passa a
  ser tratado como nome livre CANDIDATO (antes, identificadores em posição
  de chamada eram sempre funções nomeadas — a autorreferência nunca era
  capturada). Funções nomeadas/built-ins seguem filtradas sem efeito
  colateral (promoção = livres ∩ declaradas locais; resolução de captura =
  variáveis locais).
- **Limitações** (documentadas, sem anúncio inflado): closures `async` não
  são suportadas; closures não atravessam `spawn` (não portáveis — erro
  claro nos dois backends); no nativo, chamada por expressão com callee
  não-literal devolve o resultado como Inteiro (fallback — a VM despacha
  dinamicamente em runtime).
- Testes: conformidade estrita ampliada para **56** (5 novos:
  `closure_imediata`, `closure_indice`, `closure_campo`,
  `closure_recursiva`, `closure_recursiva_captura`). **165 testes** no
  total.

### v0.26.0 (entregue) — corrotinas dentro de isolates

- **Escalonador por isolate (nativo)**: corrotinas (`async/await`) agora
  rodam DENTRO de isolates. **r15** guarda a base do estado de
  escalonamento corrente — o BSS do main ou o bloco do isolate (calloc de
  ~34 KiB zerado no spawn, em `ctx+192`; o stub de entrada carrega em r15).
  As rotinas do escalonador acessam estado por `[r15 + offset]` (filas,
  futuros, contexto do agendador, coroa atual); r15 já era salvo/restaurado
  na troca de contexto (ctx[40]) e agora é SEMEADO nos contextos do
  agendador e das corrotinas (antes: zeros — o laço do agendador
  referenciaria a base 0). A main inicializa r15 na entrada (o LC_MAIN do
  Mach-O salta direto para `main` — não há wrapper `_start`).
- **Drenagem fire-and-forget**: o corpo do isolate drena as corrotinas
  pendentes antes de concluir (`_fib_aguardar_todas` do bloco do isolate) —
  espelha o loop da VM, que roda as corrotinas até terminarem.
- **Rendezvous de canal por escalonador (paridade VM)**: o canal ganha
  `esperando_sched` (48 bytes) — o `send` só faz rendezvous com receptor do
  MESMO escalonador (mesma thread — enfileirar na fila alheia seria
  corrida); entre escalonadores (main ↔ isolate) só bufferiza. O `recv`
  com corrotina local na fila suspende (rendezvous CSP) — também dentro de
  isolates; isolate sem corrotina local segue em polling (equivalente ao
  bloqueio no Condvar da VM).
- **Correção na VM (disciplina de pilha)**: `RetornarFuncao` de função
  Unit desempilhava dado do chamador (o retorno implícito/explicit sem
  valor não empilhava Unidade) — corrotinas Unit gravavam valor estranho
  no futuro e o resultado final saía trocado. O compilador agora empilha
  Unidade antes do `RetornarFuncao` (retorno explícito `return;` e
  implícito no fim do corpo — fn, método e closure).
- **Correção na VM (fire-and-forget)**: corrotina sem aguardador não deixa
  mais seu valor na pilha (pertence ao futuro) — o `join` de isolate com
  corrotinas pendentes devolve o retorno do alvo (antes: o valor da
  última corrotina, ex.: `()` em vez de `7`).
- Testes: conformidade estrita ampliada para **51** (3 novos:
  `corrotina_dentro_de_isolate`, `corrotina_fire_and_forget_isolate`,
  `corrotina_isolate_multipla`). **160 testes** no total.

### v0.25.0 (entregue) — join tipado + paridade de `print`

- **Join tipado**: `let h = spawn f(...)` rastreia o handle (tabela
  variável → função alvo, por escopo, no type checker) e `join(h)` devolve
  o resultado **com o tipo de retorno de `f`** — aritmética
  (`join(h) + 22`) e impressão com o tipo certo (`bool` → `true`, `char` →
  `x`, `f64` → `2.5`, `string` → texto) funcionam nos dois backends.
  `join(spawn f())` (direto) também é tipado; handle não rastreado (ex.:
  passado por parâmetro de função) cai no tipo dinâmico (VM) / Inteiro
  (nativo).
  - **Nativo**: `VarLocal.isolate_ret` (gravado no `spawn`, propagado em
    `let h2 = h` e `h = spawn f()`); o join carrega o resultado na
    categoria rastreada — flutuante volta em `xmm0` (o corpo do isolate
    grava os bits de `xmm0` no contexto). O spawn do nativo passa a
    aceitar `f64` e `string` como retorno do alvo (struct/array seguem com
    erro claro).
- **Correção na VM**: `print(char)` imprimia o código (`120` em vez de
  `x`) — o literal de caractere virava `Inteiro` no pool de constantes.
  Agora permanece `Caractere` (paridade com o nativo e com o próprio
  `print(s[0])`, que já imprimia o caractere).
- **Correção no nativo**: `print(Unit)` imprime `()` — paridade com a VM
  (necessário para o join tipado de isolates sem retorno).
- Testes: conformidade estrita ampliada para **48** (5 novos: `join_bool`,
  `join_char`, `join_float`, `join_texto`, `join_aritmetica`);
  `paralelismo_integracao.rs`: retorno flutuante agora executa (substitui o
  antigo teste de erro) + struct como retorno do alvo dá erro claro.
  **157 testes** no total.

### v0.24.0 (entregue) — paralelismo real no nativo: isolates `spawn`/`join`

- **Isolates no backend nativo**: `spawn nome(args)` cria uma thread do SO
  com pilha própria (1 MiB) — `clone` (flags VM|FS|FILES|SIGHAND|SYSVSEM,
  pilha via `mmap`, tid do filho gravado no contexto) no ELF freestanding;
  `pthread_create` (libSystem via PLT) no Mach-O. O handle é o ponteiro do
  contexto do isolate (Inteiro — nunca impresso em testes; na VM é id
  sequencial).
- **Contexto do isolate** (256 bytes no heap): função alvo, corpo,
  contagem de argumentos, status (0 rodando / 1 concluído / 2 erro),
  resultado, mensagem de erro, tid e argumentos (inteiros primeiro,
  depois flutuantes — desempacotagem com offsets estáticos).
- **`join(h)`**: polling do status com `nanosleep(100µs)`, recolhe a
  thread (`wait4` no ELF; `pthread_join` no Mach-O) e devolve o resultado
  (tipado estaticamente como Inteiro — a VM devolve tipo dinâmico). Erro
  dentro do isolate vira erro capturável no join ("isolate: \<msg\>"),
  como na VM.
- **Fronteira de erro**: o stub de entrada monta quadro com valor mágico
  `MAGIC_ISO` em `[rbp]` (e o ctx em `[rbp-8]`); `_fib_error` percorre a
  cadeia de `rbp` e, ao encontrar o MAGIC, formata "isolate: \<msg\>" no
  heap, grava no contexto (status 2) e encerra a thread (`pthread_exit` no
  Mach-O; `exit` no ELF). "Estou num isolate?" (canais) usa a mesma cadeia
  de `rbp` — funciona nos dois formatos (no Mach-O o intervalo de pilha da
  libSystem seria desconhecido).
- **Canais entre isolates**: buffer compartilhado sob **spinlock global**
  (`lock xchg` com `pause`); heap com bump **atômico** (`lock cmpxchg` —
  isolates alocam sem lock). Sends de isolate só bufferizam (rendezvous
  de corrotina toca o escalonador BSS do main); `recv` do main entra em
  polling quando há isolates vivos; isolates sempre fazem polling.
- **Limitações** (erro de compilação claro ou documentada): retorno do alvo
  deve ser escalar inteiro ou Unit (join é tipado estaticamente como
  Inteiro — flutuante/string dão erro claro); máx. 6 argumentos
  inteiros/ponteiro + 8 flutuantes; closures não portáveis; alvo
  async/externa/variádica não suportado; PE não suportado; corrotinas
  dentro de isolate não suportadas (o escalonador BSS é do main); pilhas
  de isolate não são devolvidas ao término; `join` com handle inválido é
  UB (sem guarda); runtime Linux não verificado no sandbox (validado por
  parser de ELF + desmontagem).
- **Correção na VM** (descoberta pelos novos testes estritos — flaky): o
  `recv` entre isolates podia **descartar a mensagem silenciosamente** quando
  o receptor chegava ao buffer vazio antes do send. A contagem
  `isolates_vivos` era por instância de VM (sempre zero dentro de um
  isolate — o recv caía no suspende legado em vez de bloquear no Condvar).
  A contagem agora é **global** (no registro de canais compartilhado):
  spawn/join incrementam/decretam as duas; o recv e a varredura de canais do
  GC consultam a global (cobrindo também isolates aninhados).
- Testes: conformidade estrita ampliada para **43** (5 novos: escalar,
  canal entre isolates, erro capturado, aninhado, múltiplos) e
  `paralelismo_integracao.rs` com 4 testes nativos (spawn/join executa,
  canal entre isolates, retorno flutuante e closure dão erro claro —
  substituindo o antigo teste de "erro claro do nativo"). **151 testes**
  no total.

### v0.23.0 (entregue) — paralelismo real: isolates `spawn`/`join` na VM

- **`spawn nome(args)`**: roda a função nomeada em um **isolate** (thread +
  instância própria de VM — modelo Erlang/Web Workers, sem compartilhamento
  de memória) e devolve o identificador (i64). Isolates podem criar isolates
  (aninhado). `join(h)` espera o isolate e devolve seu resultado (tipo
  dinâmico — o verificador não conhece o retorno do isolate).
- **Comunicação por canais** (message passing): o registro de canais virou
  **compartilhado** (`Arc<Mutex<Registry>>` + ids globais únicos) — `Canal`
  é portável entre isolates; `recv` entre isolates bloqueia a thread no
  **Condvar** (corrotinas locais mantêm a semântica de suspensão — recv só
  bloqueia a thread quando não há corrotina local rodável e há isolates
  vivos). Sends bufferizados acordam receptores de outros isolates.
- **`Valor: Send`**: `Texto(Rc<…>)`→`Arc`, `Celula`/células de closure
  `Arc<RefCell>`→`Arc<Mutex>` (`Arc<RefCell>` não é `Send` — `Send` exige
  `Sync`). PartialEq manual (Mutex não tem PartialEq) com a mesma semântica
  estrutural. Células/closures/futuros são **rejeitados como argumento de
  spawn** (erro claro — pertencem ao isolate de origem); canais são aceitos.
- **Erros entre isolates**: falha dentro do isolate vira erro de execução no
  `join` — capturável com `try/handle`.
- **GC**: varredura de canais só roda sem isolates vivos (a VM principal não
  conhece referências dentro dos frames dos isolates); futuros são locais —
  varridos sempre.
- **Mangling**: `spawn nome` passa pela resolução de módulos (nomes
  `@m<hash>.funcao`), como chamadas normais.
- **Nativo**: erro de compilação claro para `spawn` (threads clone/pthread +
  canais com sincronização são fase futura).
- Testes: `tests/paralelismo_integracao.rs` (10) — escalar, texto, canal
  entre isolates (rendezvous + ordem via join), erro capturável, múltiplos
  isolates, aninhado, argumento não portável, join inválido, cache
  incremental (tag 25 da serialização) e erro claro do nativo.
  **143 testes** no total (conformidade estrita: 38 — spawn/join é VM-only).

## 12.4 Changelog

### v0.22.0 (entregue) — closures no nativo + correção do `while` nativo

- **Closures (lambdas) no backend nativo** — paridade estrita com a VM:
  - Closure = ponteiro para objeto `{código, env}` (16 bytes) no heap
    (`_fib_alloc` — bump/mmap no ELF freestanding, libSystem no Mach-O).
  - Captura por referência: célula de 8 bytes por variável (alocada na
    promoção — `let` capturado ou parâmetro na entrada); env =
    `{n, célula₀…}` compartilhado entre closures da mesma variável
    (padrão contador e fábricas que sobrevivem ao frame).
  - Chamada indireta: argumentos em slots temporários (classificação por
    valor — tipos garantidos pelo type checker), `r11` = closure, `r10` =
    env, `call *rax`. Objetos de closure aninhados/células via deref.
  - Corpo emitido de forma diferida (rótulo `<fechamento_N>`, após todo o
    código de topo); `CodeImm` resolve o endereço do corpo no pacote.
  - Propagação de `eh_closure`/`closure_ret` (declaração, atribuição,
    parâmetros anotados `fn(...)`, chamadas com retorno de função).
  - Limitações honestas: chamada imediata (`fn(){}()`) e via campo só na
    VM; recursão via closure e closures `async` não suportadas; PE/Windows
    dá erro claro (heap já era não-suportado lá).
- **Bug histórico do `while` nativo corrigido** (descoberto pelos testes de
  closure em laço; presente desde antes da v0.21.0 — verificado com o
  binário released): a condição era compilada **uma única vez** antes do
  label do loop e o volta do laço saltava para o `test rax`, reusando o
  resultado velho (corrompido pelo corpo) — laços com condição mutável
  (`while i < 3 { i = i + 1; }`) giravam para sempre no nativo. A condição
  agora é reavaliada a cada iteração (como na VM). A suíte anterior não
  cobria o padrão (loops com condição fixa/`break`).
- Testes: 7 estritos novos (contador compartilhado, fábrica, ordem
  superior, aninhamento/re-exporto, erro capturado, float, `while`
  mutável) + `nativo_contador_funciona`, `closure_float`,
  `closure_dentro_de_corrotina` em `closures_integracao.rs`.
  **38 estritos, 132 testes** no total.

## 12.4 Changelog

### v0.21.0 (entregue) — closures/upvalues na VM

- **Lambdas `fn(params): tipo { corpo }` como expressão**, com captura
  **por referência** (upvalues): variáveis locais da função envolvente
  capturadas por closure viram células compartilhadas (`Rc<RefCell<Valor>>`
  na VM) — leituras/escritas atravessam a célula; dois closures sobre a
  mesma variável compartilham estado (padrão contador); a célula vive no
  heap — a closure **sobrevive ao frame criador** (fábricas de closure).
- **Tipos de função** `fn(T1, ...): TRet` em parâmetros/retornos (parser e
  type checker — funções de ordem superior).
- **Lambdas aninhadas** re-exportam capturas (alcançam a função envolvente);
  `let` dentro do lambda sombreia variável externa.
- Compiler: análise de capturas (nomes livres × declarados), `CriarFechamento`
  com descritores (destino, origem), `Celular` na promoção de capturadas
  (declarações e parâmetros na entrada), emissão **diferida** dos corpos
  (nunca inline no fluxo de código) e `ChamarFechamento` para chamadas via
  variável local ou expressão de closure. O opcode `FecharUpvalue` (morto,
  "não implementado") foi removido — com células no heap não existem
  upvalues "abertas" a fechar.
- Erros dentro de closure chamada sob `try/handle` são capturados
  (unwinding entre frames, v0.20.0).
- **Nativo**: erro de compilação claro ("disponível apenas na VM") — o
  suporte nativo é fase futura (células compartilhadas exigem heap e
  chamada indireta no runtime).
- Testes: `tests/closures_integracao.rs` (12) — contador compartilhado,
  fábrica sobrevive ao frame, ordem superior, captura de parâmetro,
  aninhamento/re-exporto, sombra, captura em laço, erro capturado, erro
  claro do nativo e round-trip do cache incremental com lambda.
  **123 testes** no total (conformidade estrita: 31 — closures são VM-only).

## 12.4 Changelog

### v0.20.0 (entregue) — captura de erros entre frames (unwinding)

- **`try/handle` agora captura erros de função chamada dentro do bloco** —
  a limitação "captura não traversa frames" (presente desde a v0.12.0) foi
  eliminada nos dois backends, com paridade estrita:
  - **VM**: o loop de execução desempilha frames e propaga o erro ao
    chamador até um handler registrado; o campo `chamador` no `Frame` é
    necessário porque corrotinas suspensas ficam intercaladas na pilha de
    frames (o topo não é necessariamente o chamador). Handlers do frame
    removido são limpos (mesmo critério do `RetornarFuncao`).
  - **Nativo**: `_fib_error(rdi = msg)` percorre a cadeia de `rbp`
    consultando `__registro_tries` (registro global no fim do código:
    `{inicio, fim, handler, msg_off}` por bloco `try`, endereços absolutos
    via fixups `CodeImm`). Sites de erro sem `try` no frame passam a chamar
    `_fib_error` (antes: `_fib_abort` direto). `_fib_abort` é sempre
    emitido (alvo final sem handler).
  - **Corrotinas são fronteiras**: erro não capturado dentro de corrotina é
    erro do programa (exit 1, mensagem no stderr) — o trampolim nativo
    encerra a cadeia com `rbp = 0` (o rbp herdado da troca de contexto não
    pertence à pilha da corrotina); a VM devolve o erro do `executar`.
  - `return` dentro de `try`: handlers do frame são limpos no retorno
    normal (VM já fazia; nativo não registra handlers em runtime).
- Testes: 6 estritos novos (`captura_erro_entre_frames`,
  `handler_mais_proximo_captura`, `try_com_retorno_dentro`,
  `corrotina_captura_interna`, `erro_nao_capturado_encerra` e
  `corrotina_erro_nao_capturado` — novo macro
  `teste_conformidade_erro` compara stdout + exit code de programas que
  falham) + `interrogacao_entre_frames` (VM-only, `?` via
  `string_para_inteiro`). **31 estritos, 111 testes**.

## 12.4 Changelog

### v0.19.0 (entregue) — Fase 2: módulo `fs` na VM

- **`fs::ler_arquivo(caminho: string): string`**, **`fs::escrever_arquivo(caminho,
  conteudo: string): Unit`** e **`fs::existe(caminho: string): bool`** —
  implementação na VM com `std::fs` (ids nativos 9–11 na tabela genérica;
  resolução `fs::` reaproveita o registro da Fase 0, sem `import`).
- Semântica de erro (substitui a spec planejada antiga com `Result`): falha
  de I/O é **erro de execução** — capturável com `try/handle` (mensagem com
  o caminho e o detalhe do sistema); `fs::existe` nunca falha (erro vira
  `false`). Leitura exige UTF-8 válido (inválido = erro capturável).
- **Backend nativo**: erro de compilação claro ("disponível apenas na VM —
  execute com `fib run`") para `fs::*` e também para `ler_linha`/
  `string_para_inteiro`/`inteiro_para_string` (antes: "função não
  declarada"). Sem conformidade estrita para built-ins VM-only.
- Testes: `tests/fs_integracao.rs` (7) — round-trip, sobrescrita, existe
  antes/depois, erro de leitura, captura via `try/handle`, diretório
  inexistente e erro claro do nativo. Suíte: **104 testes**.

## 12.4 Changelog

### v0.18.0 (entregue) — Fase 1 (time): `time::agora()`

- **`time::agora(): i64`** — milissegundos desde o epoch Unix. **Primeiro
  built-in com namespace**: exercita de ponta a ponta o registro genérico da
  Fase 0 (`time::agora` na tabela de `builtins.rs`; `modulos.rs` resolve
  `time::agora` → built-in sem alterar imports de usuário). VM: `SystemTime`;
  nativo: `gettimeofday` (syscall 96 no Linux/ELF freestanding; libSystem via
  PLT no macOS — syscall direta é bloqueada com SIGSYS).
- Invariantes de conformidade (valor absoluto difere entre execuções):
  positivo, monótono entre chamadas, grandeza de ms-epoch (> 1e12) — teste
  estrito `time_agora_invariantes` (25 estritos, 97 no total).
- Depuração com lldb/otool/llvm-objdump revelou e corrigiu dois defeitos do
  primeiro corte: `tv_usec` lido do slot errado (struct cresce em direção a
  `rbp`) e buffer sem inicialização (resíduo de pilha vazava para o cálculo).
  Buffer agora é pré-zeroado (defensivo).
- `time::dormir(ms)` **não implementado**: a semântica (suspender a corotina
  em vez de bloquear a thread, com deadlines no escalonador) será definida
  antes — ver `13-status-funcionalidades.md`.

## 12.4 Changelog

### v0.17.1 (entregue) — Fase 0: registro genérico de built-ins

- **`src/builtins.rs`**: tabela única de built-ins (nome, aridade, parâmetros,
  tipo de retorno, forma de execução — chamada nativa por id ou opcode
  dedicado de canal). O type checker, o compilador de bytecode e a VM
  consultam a tabela em vez de listas de nomes espalhadas; ids das chamadas
  nativas (0–7) são constantes estáveis (`ID_PRINT`…`ID_DORMIR`) — o formato
  do bytecode não muda.
- **Resolução `modulo::funcao` no carregador de módulos**: `fs::ler_arquivo`
  é consultado na tabela como `"fs.ler_arquivo"` (notação de ponto), como
  fallback quando o namespace não é módulo do usuário nem tipo de enum —
  namespaces de usuário têm precedência e o import de arquivos `.fib` não
  muda. Nenhum built-in com namespace está registrado ainda (a mecânica
  prepara as fases de biblioteca padrão).
- **6 testes unitários** de consistência da tabela (nomes/ids únicos,
  aridade == parâmetros, ids históricos estáveis). Suíte: **96 testes**.
- Bug pré-existente corrigido: braço `Valor::Nulo` duplicado (inatingível)
  em `print_nativa` da VM.
- Lacuna pré-existente documentada (verificada com o binário v0.17.0 original):
  `ler_linha`/`string_para_inteiro`/`inteiro_para_string` funcionam na VM,
  mas o backend nativo não gera chamadas explícitas a essas três funções
  (conversão implícita via `+` funciona nos dois).

## 12.4 Changelog

### v0.17.0 (entregue) — ELF Linux estático freestanding (sem libc)

- **`_fib_alloc`/`_fib_calloc`** substituem todas as chamadas a
  `__plt_malloc`/`__plt_calloc` (15 pontos): no Linux/ELF, bump allocator
  sobre `mmap` (64 MiB, sem `free`/GC — honestidade: laços que alocam
  repetidamente podem esgotar o heap, abortando com mensagem clara); no
  macOS/Mach-O, delegação (tail-jump) para `malloc`/`calloc` do libSystem,
  pois syscalls diretas são bloqueadas (SIGSYS).
- Resultado: programas **sem `extern "C"`** geram ELF **estático
  freestanding** — `_start` próprio, syscalls diretas
  (`write`/`read`/`exit`/`nanosleep`/`mmap`), sem libc, sem PLT, sem
  PT_INTERP/PT_DYNAMIC. Validado por parser de ELF + desmontagem
  `llvm-objdump` (execução não testada no sandbox de desenvolvimento).
- Com `extern "C"` o ELF continua dinâmico (`libc.so.6`) — o FFI é o único
  motivo remanescente para enlace dinâmico.
- **Windows/PE32+**: heap agora recebe erro de compilação claro (o backend PE
  não tem tabela de imports; antes gerava binário quebrado em runtime).
- Correções no `_fib_alloc` encontradas na desmontagem: tamanho preservado na
  pilha através do `mmap` inicial e recarga de `HEAP_TOP` antes da escrita.
- 90 testes seguem verdes (conformidade estrita: 24).

### v0.16.0 (entregue) — `dormir(ms)` na linguagem (VM e nativo)

- **`dormir(milissegundos: i32): Unit`**: pausa a execução — VM com
  `thread::sleep` e nativo com `nanosleep` (syscall Linux 35; libSystem via
  PLT no macOS), com `timespec` montado em slots do frame. No modelo
  cooperativo, a pausa suspende o programa inteiro (todas as corrotinas).
- Testado com `dormir(2000)` (~2,03 s medidos no binário nativo) e em
  corrotinas (`async fn` com `dormir` + `await`).
- Conformidade estrita ampliada: teste `dormir_pausa_execucao` (24 estritos,
  90 testes).

### v0.15.0 (entregue) — escalonador de corotinas: canais e async/await no nativo

O último grande bloco do runtime nativo, com paridade estrita à VM (todos os
22 testes de conformidade agora executam o binário e comparam stdout e código
de saída):

- **Troca de contexto manual** (`_fib_trocar_contexto`): salva/restaura os
  registradores callee-saved + rsp + rip — funciona idêntico em Linux (ELF64)
  e macOS (Mach-O), sem depender de `ucontext`.
- **Escalonador de corotinas**: fila circular de corotinas prontas (globals no
  BSS, acessados via novo fixup `BssImm`), contexto próprio do agendador com
  pilha dedicada; `await` suspende a corotina atual e o agendador executa a
  próxima pronta; corotina concluída acorda quem aguarda seu futuro
  (rendezvous de futuro); fire-and-forget no epílogo da main.
- **`async fn` no nativo**: a chamada cria corotina (pilha de 256 KiB via
  `malloc`) + futuro, salva os argumentos da ABI nos registradores e devolve o
  id do futuro; o trampolim da corotina restaura os registradores, executa a
  função, grava o valor no futuro e devolve o controle ao agendador.
- **Canais CSP no nativo**: `canal_novo()` aloca `{buf, len, cap, esperando,
  entregue}`; `send` entrega direta ao receptor suspenso (rendezvous) ou
  bufferiza com crescimento automático; `recv` lê do buffer ou suspende a
  corotina até um `send` entregá-la.
- **Infraestrutura**: novos fixups `BssImm` (endereço de global no BSS) e
  `CodeImm` (endereço absoluto de rótulo) nos três formatos (ELF64, Mach-O,
  PE32+); o backend PE32+ passou a aplicar fixups (antes gerava chamadas sem
  relocação).
- **Conformidade estrita completa**: 23 testes — TODOS executam o binário
  nativo e comparam stdout e código de saída com a VM (`canal_envio_recebimento`
  e novo `canal_produtor_consumidor` incluídos); 89 testes no total.

### v0.14.0 (entregue) — dispatch de traits e concatenação de float no nativo

- **Dispatch de traits/`impl` no nativo** (`obj.metodo(args)`): compila cada
  método de `impl` como função `"Tipo.metodo"` (com `self` tipado pelo tipo
  alvo) e o nativo despacha **estaticamente** pelo tipo do receptor — semântica
  idêntica ao `ChamarMetodo` da VM (não há subtipagem na linguagem; o tipo do
  struct é sempre o estático). Funciona com múltiplos `impl` da mesma trait,
  métodos com argumentos e `impl` inerente (`impl Ponto { ... }`).
- **Campos float em structs no nativo**: blocos de 8 bytes por campo; float
  armazenado como f64 (mesma promoção de F32→F64 dos parâmetros).
- **Concatenação de float no nativo** (`"x=" + (0.1 + 0.2)` → `"x=0.3"`):
  `_float_para_string` + `_frac_para_string` (10 dígitos com zeros à esquerda,
  trim de zeros à direita), mesma matemática de `formatar_float` da VM
  (arredonda para 10 casas, metade para longe de zero); NaN → `"NaN"`,
  infinito → `"inf"`/`"-inf"`.
- **Conformidade estrita ampliada**: `concatenacao_texto_float` e
  `traits_e_impl_dispatch` (19 estritos + 3 com diagnóstico limpo); 88 testes.
- **Ainda não gerado no nativo (erro claro)**: canais e `async/await` — exigem
  o escalonador de corrotinas, o último grande bloco do runtime.

### v0.13.0 (entregue) — built-ins de array e structs/arrays como parâmetro/retorno no nativo

Itens menores do runtime nativo, com paridade estrita à VM:

- **`array_tamanho(arr)`** no nativo: lê o campo `len` do cabeçalho do array.
- **`array_empurrar(arr, valor)`** no nativo: rotina `_array_empurrar` que
  retorna um **novo** array (cabeçalho + buffer) com os elementos copiados e o
  valor acrescentado — semântica de valor da VM (o original não muda).
- **Structs como parâmetro/retorno** no nativo: `Tipo::Nomeado(struct)` vira
  `Categoria::Ponteiro`; parâmetros de struct carregam o tipo (para `obj.campo`
  resolver o offset); structs registrados em pré-passagem (função pode usar
  struct declarado depois).
- **Arrays (`Vec<T>`) como parâmetro/retorno** no nativo: `Tipo::Vetor` vira
  `Categoria::Ponteiro`.
- **Conformidade estrita ampliada**: `array_tamanho_e_empurrar` e
  `struct_e_array_como_parametro_e_retorno` (17 estritos + 3 com diagnóstico
  limpo); 86 testes.
- **Falta (limitação honesta)**: concatenação de float no nativo. A VM usa o
  *shortest round-trip* do Rust (`format!("{}", f64)`); replicar fielmente exige
  um algoritmo tipo Ryu/Grisu. A formatação de float impressa (`_print_float`)
  já usa "arredonda 10 casas + remove zeros", idêntica à VM para valores comuns
  mas não para todos — a concatenação de float ficará para um passo dedicado.

### v0.12.0 (entregue) — `try/handle` e `?` no backend nativo (runtime de erros)

Primeiro peça do runtime nativo: tratamento de erros capturável.

- **Unwinding em tempo de compilação**: o `try` é compilado inline e o
  compilador emite salto direto ao handler para erros do próprio bloco —
  casando exatamente com a semântica "mesmo frame" da VM (erro em função
  chamada não é capturado). Sem `setjmp/longjmp` nem pilha de handlers em
  runtime.
- **Erros capturáveis** com as mesmas mensagens da VM: `"Divisão por zero"`
  (divisão/módulo inteiro por zero, antes SIGFPE), `"Índice de array fora dos
  limites"` (indexação OOB) e `"valor nulo propagado com '?'"`.
- **Operador `?`** (`PropagarErro`): levanta erro capturável quando o valor é
  nulo; nos demais casos repassa o valor.
- **`handle e => { ... }` vincula `e`** à mensagem; `else` sem `handle` é o
  fallback de erro (como na VM); `try` aninhado: o handler interno captura
  primeiro.
- **Erro não capturado**: `_fib_abort` escreve a mensagem no stderr e encerra
  com código 1 (igual ao propagar erro sem handler na VM).
- **Conformidade estrita ampliada**: `try/handle` e `?` saem de "VM real + erro
  limpo" para comparação real de stdout/código de saída (15 estritos + 3 com
  diagnóstico limpo); novo teste `try_captura_oob_e_interrogacao`.

### v0.11.0 (entregue) — `match`, structs, arrays e concatenação mista no nativo

Amplia o subconjunto do backend nativo com paridade estrita à VM (binário
executa; stdout e código de saída comparados):

- **`match`** no nativo: padrões de literal inteiro, curinga `_` e
  identificador (liga o valor a uma variável local); sem correspondência, o
  resultado é o próprio sujeito — igual à VM.
- **Structs** no nativo: `Nome { campo: valor }` aloca a instância no heap
  (`malloc`) com layout de campos em offsets fixos; `obj.campo` lê o campo.
- **Arrays** no nativo: `[e1, e2, ...]` aloca cabeçalho `{ data, len, cap }` +
  buffer de elementos inteiros; `arr[i]` lê o elemento.
- **Concatenação texto+número/bool/nulo** no nativo: `_int_para_string` e
  conversões inline (bool → "true"/"false", nulo → "null", char), replicando
  `valor_para_texto_concat` da VM.
- **Conformidade estrita ampliada**: `match`, structs, arrays e concatenação
  mista passaram de "VM real + erro limpo no nativo" para comparação real de
  stdout/código de saída (12 testes estritos + 5 com diagnóstico limpo).
- **Limitações mantidas (erro claro no nativo)**: `try/handle`, `?`, canais,
  `async/await`, dispatch de traits, concatenação de float, `array_tamanho`/
  `array_empurrar`, structs/arrays como parâmetro/retorno de função.

### v0.10.1 (entregue) — Conformidade VM/nativo verificada por execução real

Correções no backend nativo macOS (Mach-O) expostas ao tornar a suíte de
conformidade estrita (o binário nativo agora precisa **executar** e bater com
a VM em stdout e código de saída):

- **Mach-O executável**: `__PAGEZERO` adicionado (obrigatório em executáveis
  de 64 bits), `__TEXT` passando a incluir o cabeçalho no offset 0,
  `LC_UNIXTHREAD` substituído por `LC_MAIN`, `cpusubtype` corrigido para
  `CPU_SUBTYPE_X86_64_ALL`, `LC_LOAD_DYLINKER` (0x0e) no lugar de
  `LC_ID_DYLINKER`, alinhamento de seções e `stroff` da `LC_SYMTAB` corrigidos.
- **Enlace dinâmico real no macOS**: `__la_symbol_ptr`, `LC_DYSYMTAB`,
  `LC_DYLD_INFO_ONLY` e opcodes de bind do dyld (`_write`, `_exit`, `_malloc`),
  com stubs PLT corrigidos. As rotinas de impressão passaram a chamar
  `write`/`exit` do libSystem em vez de `syscall` direta (que o macOS mata com
  SIGSYS fora de binário assinado).
- **Fixups aplicados no Mach-O**: chamadas e ponteiros de string estavam com
  deslocamento zero.
- **Números de syscall do macOS corrigidos**: `SYS_write = 4` (estava `1`).
- **Formatação de float idêntica à VM**: `_print_float` reescrito para
  arredondar em 10 casas e remover zeros à direita (`0.1+0.2` → `0.3`,
  `2.0` → `2`), com sufixo correto e sem lixo no buffer.
- **Concatenação de strings no nativo**: `_str_concat` + `malloc` via PLT;
  texto+texto funciona nos dois backends. Texto com valor não-texto ainda dá
  erro claro no nativo (limitação documentada).
- **Suíte de conformidade estrita**: 7 testes comparam stdout **e** código de
  saída entre VM e binário nativo executado de verdade; os 7 de recursos ainda
  não nativos exigem execução real na VM e diagnóstico limpo no compilador.
- **Teste de módulos tornado estrito**: `build_nativo_multi_arquivo_e_conformidade_com_vm`
  agora executa o binário e compara stdout/código de saída.

### v0.10.0 (entregue) — Múltiplos arquivos/módulos e compilação incremental

Substitui o esqueleto de `import` (ignorado pelos três estágios do compilador)
por um carregador de módulos real, compartilhado pela VM e pelo backend nativo:

- **Resolução de arquivos**: `import util;`, `import utils.matematica;`,
  `import util as u;`, `from util import { soma, LIMITE as L };` e caminhos
  entre aspas (`import "lib/helpers.fib";`), relativos ao arquivo atual ou à
  raiz do projeto (`lume.toml`).
- **Acesso qualificado**: `modulo::funcao(...)`, `apelido::funcao(...)` e
  `modulo.funcao(...)` (além de chamadas não qualificadas para `import modulo;`
  e `from ... import`).
- **Visibilidade real**: somente declarações `pub` são exportadas; símbolos
  privados produzem erro explícito. Conflitos entre imports são reportados.
- **Isolamento de namespaces**: mangling determinístico por caminho relativo
  (`@m<hash>.simbolo`), evitando colisões entre módulos. `main` do arquivo de
  entrada permanece como ponto de entrada.
- **Ciclos**: detecção com trilha completa (`a.fib -> b.fib -> a.fib`).
- **Constantes literais `pub const`**: inlinadas no importador, funcionando
  tanto na VM quanto no backend nativo.
- **Compilação incremental**:
  - cache persistente de AST resolvida em `.fib_cache/v1` (serialização binária
    própria, sem dependências externas); módulos cujo código e cujas
    dependências diretas não mudaram são reaproveitados sem lexar/parsear;
  - cache de artefatos para `fib build` e `fib build-native` (fingerprint do
    grafo de módulos + versão + alvo), reutilizando o binário quando nada
    mudou;
  - flag `--no-cache` para builds limpos em `run`, `build` e `build-native`.
- **Paridade VM/nativo**: os dois backends recebem a mesma AST achatada e
  mangulada; 7 testes de conformidade exigem compilação nativa + saída igual,
  e 7 testes de recursos ainda não gerados em nativo (arrays, structs,
  `try/handle`, canais, `async/await`) exigem execução real na VM e erro
  diagnóstico limpo no nativo.
- **Exemplo multi-arquivo**: `fibonacci-compiler/exemplos/modulos/`.
- **80 testes automatizados** (`cargo test --release`), todos passando.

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

### v0.9.1 (entregue) — Gerenciamento de memória integrado (GC mark-and-sweep)

Integração do `gc.rs` ao ciclo de vida dos valores da VM:

- **Heap de objetos GC**: `gc_objetos: Vec<Option<Valor>>` registra valores
  complexos (arrays, structs) alocados durante a execução para rastreamento
  e estatísticas de memória.
- **Coleta automática mark-and-sweep**: a cada N iterações do loop principal
  (configurável, padrão 100.000), a VM executa `gc_coletar_lixo()` que marca
  a partir das raízes (pilha, locais de todos os frames, globais) e remove
  objetos inalcançáveis.
- **Roots da marcação**: pilha de valores, locais de todos os frames ativos,
  e variáveis globais. A marcação segue o grafo de valores aninhados
  (arrays/structs) via `extrair_referencias_gc`.
- **Proteção contra referências inválidas**: valores são armazenados
  diretamente na pilha (não via GcRef), então não há risco de índice
  apontar para objeto coletado. O Rust gerencia a memória dos valores por
  posse e `Rc<String>`; ciclos de referência são impossíveis.
- **Testes de pressão de memória**: 4 testes novos (`vm::testes_memoria`)
  verificam que arrays e structs em laços longos são executados corretamente
  e que o rastreamento de objetos funciona. Smoke test: 100.000 iterações
  com array + corrotina concluem com ~31 MB de RSS.

### v0.9.0 (entregue) — Traits e `impl` funcionais na VM

**Traits/generics: parser aceita, verificação limitada → implementação de verdade.**

- **`trait Nome { ... }`**: declara contrato de métodos, registrado no contexto
  de tipos e usado na verificação de chamadas.
- **`impl Trait for Tipo { ... }`**: implementa o contrato; o type checker
  verifica que todos os métodos da trait existem (erro claro caso faltem) e
  aridade correta de `impl <Trait> for <Tipo>`.
- **`impl Tipo { ... }`**: implementação inerente (sem `for`).
- **`self` como primeiro parâmetro de método** (sem anotação de tipo, estilo
  Rust); `self.nome` acessa campos da estrutura; `return` dentro do método
  funciona.
- **Dispatch em runtime**: opcode `ChamarMetodo` (0x65) consulta a tabela
  `tabelas_impl` do chunk ("Tipo.metodo" → função) e cria o frame com `self`
  no slot 0. `self.lado` etc. resolvem via `AcessoCampo`.
- **Valores de estrutura carregam o nome do tipo** (`Valor::Estrutura(nome,
  campos)`) para o dispatch funcionar.
- **Testes**: `tests/traits_integracao.rs` (4 testes: `self`+`for`, múltiplos
  impls, método dentro de `async`, impl inerente) + exemplo
  `exemplos/traits.fib` (retângulo/círculo/ponto). **Total: 53 testes.**

### v0.8.1 (entregue) — Gerenciamento de memória real (sem vazamento)

Denúncia: `runtime.rs` dizia "alocação simples sem GC ativo" e programas longos
vazariam memória. Auditoria e correção:

- **Diagnóstico honesto**: valores (strings/arrays/structs) **já não vazam** —
  posse + `Rc` do Rust liberam cada valor e ciclos são impossíveis (containers
  não guardam referências cruzadas). `runtime.rs` era código morto (ninguém o
  usava) e seu comentário descrevia uma arquitetura inexistente. **Removido.**
- **Vazamento real encontrado e corrigido**: os registros `canais`/`futuros` da
  VM nunca eram limpos — laços longos com `canal_novo()`/`async fn` cresciam
  sem limite. Implementado `VM::limpar_registros()`: mark-and-sweep com raízes
  na pilha, locais de todos os frames, globais, buffers e valores de futuros;
  canais saem só vazios e sem espera bloqueada, futuros só concluídos; gatilho
  amortizado a cada 512 entradas. Corrigida ainda uma ordem crítica: o valor
  novo é empilhado (raiz de marcação) **antes** da limpeza.
- **`gc.rs` (heap generacional experimental)**: segue desacoplado da VM, agora
  documentado como tal no cabeçalho (não é "GC a ser ligado" — a VM não usa
  heap indexado).
- **4 testes novos** (`vm::testes_memoria`): registros de 2000 canais e 2000
  corrotinas ficam limitados; canal vivo e futuro aguardado sobrevivem às
  limpezas. **Total: 49 testes passando.**
- Smoke de memória: 5000 iterações com canal + corrotina concluem com ~1.6 MB
  de RSS.

### v0.8.0 (entregue) — Auditoria completa: tudo que a documentação anuncia, confirmado
Auditoria recurso por recurso (ver `13-status-funcionalidades.md`): cada construção
documentada foi testada com programas executáveis. Tudo que estava incompleto foi
implementado de verdade; o que continua parcial está declarado na tabela de limitações.

- **`try/handle` com captura REAL de erros**: a VM registra o handler (`Tentar` guarda
  IP + marca da pilha), faz unwind em erro, salta para o handler e empilha a mensagem.
  `handle e => { ... }` vincula `e` (string) a uma variável local; `handle _ =>` descarta.
  Corrigido o deslocamento de +3 bytes do Pulo inicial que corrompia o IP do handler.
  Antes: erro dentro de `try` derrubava o programa.
- **`break` e `continue` implementados**: existiam só na documentação (o exemplo do guia
  falhava no parse). Agora são comandos reais na AST/parser/compiler, com saltos de 16
  bits na VM **e** rótulos no compilador nativo.
- **Operador `?` consertado**: o parser descartava o operando (`f(x)?` estourava a pilha).
  `?` sobre `Null` levanta erro capturável por `try/handle`; sobre valor não-nulo, passa.
- **Corrotinas `async/await` executando de verdade**: `async fn` nem parseava (erro de
  sintaxe por consumo duplo de `fn`). Criado o opcode `ChamarAsync` (frame de corrotina +
  Futuro + fila do escalonador); `await` suspende e retoma com o valor; corrotinas
  pendentes rodam antes do fim (fire-and-forget). `await` na VM deixou de ser skeleton.
- **Canais CSP consertados**: `send` como instruct estourava a pilha (não empilhava o
  resultado); emissor bloqueado por buffer cheio **descartava o valor**; receptor
  bloqueado não recebia valor na retomada. Agora há rendezvous real (send entrega a
  receptor bloqueado), valor pendente preservado e exemplo produtor–consumidor testado.
- **Type checker**: `canal_novo()` tipado como `Canal(Unidade)` dinâmico (compatível com
  `Chan<T>`); `await expr` tipado com o tipo interno; `e` de handler tipado como string.
- **Concatenação de strings com `+` implementada**: `"Olá, " + nome` falhava no
  type checker ("exige tipos numéricos") apesar de aparecer na documentação; agora
  `string + qualquer` concatena (números/booleanos/chars convertidos no runtime).
- **16 testes novos**: `tests/concorrencia_integracao.rs` (13: captura de erros 5,
  `?` 1, break/continue 3, async/await 2, canais 2) e `tests/strings_integracao.rs`
  (3). **Total: 45 testes passando.**
- **Exemplos reais adicionados**: `exemplos/async_basico.fib` e
  `exemplos/produtor_consumidor.fib`, ambos executados e verificados.
- **Documentação auditada**: guia 4.8/4.9 reescritos (removida a sintaxe fantasma
  `Chan<T>::new()`, blocos `async {}`, `dormir()`, `Result` em runtime), biblioteca
  padrão (06) com banner de status real, referência técnica (05) e receitas (11)
  corrigidas, README com a lista de recursos reais.

### v0.7.6 (entregue)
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
