# 4. Guia da linguagem

Este guia cobre todos os recursos da linguagem fibonacci com explicação, sintaxe, exemplos e erros comuns.

## 4.1 Variáveis e tipos

### Declaração de variáveis

Variáveis são imutáveis por padrão. Use `let mut` para permitir reatribuição.

```fibonacci
let nome: string = "Ada";      // imutável
let mut contador: i32 = 0;     // mutável
contador = contador + 1;
```

A inferência de tipos funciona para variáveis locais:

```fibonacci
let x = 42;          // inferido como i32
let y = 3.14;        // inferido como f64
let ativo = true;    // inferido como bool
```

No entanto, **parâmetros de funções e variáveis globais exigem tipo explícito**:

```fibonacci
let PI: f64 = 3.14159;   // global: tipo obrigatório
fn dobro(valor: i32): i32 {  // parâmetro: tipo obrigatório
    return valor * 2;
}
```

### Tipos primitivos

| Tipo | Tamanho | Descrição |
|------|---------|-----------|
| `i8` | 8 bits | Inteiro com sinal |
| `i16` | 16 bits | Inteiro com sinal |
| `i32` | 32 bits | Inteiro com sinal (padrão para literais inteiros) |
| `i64` | 64 bits | Inteiro com sinal |
| `u8` | 8 bits | Inteiro sem sinal |
| `u16` | 16 bits | Inteiro sem sinal |
| `u32` | 32 bits | Inteiro sem sinal |
| `u64` | 64 bits | Inteiro sem sinal |
| `f32` | 32 bits | Ponto flutuante |
| `f64` | 64 bits | Ponto flutuante (padrão para literais flutuantes) |
| `bool` | — | `true` ou `false` |
| `char` | 32 bits | Ponto de código Unicode |
| `string` | — | Texto UTF-8 imutável |
| `Unit` | — | Tipo vazio, um único valor implícito |
| `Null` | — | Valor `null`, usado principalmente em FFI |

### Conversão de tipos

**Promoção numérica automática:** em operações aritméticas e comparações,
misturar inteiro e ponto flutuante promove o inteiro para `f64`:

```fibonacci
let x: f64 = 2.5 + 3;      // 3 é promovido para 3.0 → 5.5
let y: f64 = 10.0 / 4;     // 4 é promovido → 2.5
let ok: bool = 3.14 > 3;   // comparação mista permitida
```

Operações entre dois inteiros continuam inteiras (`7 / 2 == 3`); para divisão
fracionária use ao menos um operando float (`7.0 / 2.0 == 3.5`).

Para conversões explícitas e que podem falhar, use as funções da biblioteca:

```fibonacci
let texto: string = "42";
let n: i64 = string_para_inteiro(texto);   // string → inteiro (null se inválida)
let s: string = inteiro_para_string(100);  // inteiro → string
```

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `tipo incompatível` | Atribuir `string` a variável `i32` | Use conversão explícita ou verifique o tipo |
| `variável não declarada` | Usar `x` sem `let` | Declare com `let x: tipo = valor;` |
| `não é possível atribuir a variável imutável` | Reatribuir `let` sem `mut` | Use `let mut x` |

---

## 4.2 Operadores

### Aritméticos

| Operador | Descrição | Exemplo |
|----------|-----------|---------|
| `+` | Adição | `a + b` |
| `-` | Subtração | `a - b` |
| `*` | Multiplicação | `a * b` |
| `/` | Divisão | `a / b` |
| `%` | Resto | `a % b` |
| `-` (unário) | Negação | `-a` |

### Relacionais e igualdade

| Operador | Descrição |
|----------|-----------|
| `==` | Igualdade |
| `!=` | Diferença |
| `<` | Menor que |
| `>` | Maior que |
| `<=` | Menor ou igual |
| `>=` | Maior ou igual |

### Lógicos

| Operador | Descrição | Short-circuit |
|----------|-----------|---------------|
| `&&` | E lógico | Sim |
| `\|\|` | Ou lógico | Sim |
| `!` | Não lógico | — |

### Atribuição composta

| Operador | Equivalente |
|----------|-------------|
| `+=` | `a = a + b` |
| `-=` | `a = a - b` |
| `*=` | `a = a * b` |
| `/=` | `a = a / b` |
| `%=` | `a = a % b` |

### Precedência (da maior para a menor)

1. `.` `()` `[]` `?` (acesso a membro, chamada, indexação, propagação de erro)
2. Unários: `!` `-` `+` `await` `send` `recv`
3. `*` `/` `%`
4. `+` `-`
5. `<` `>` `<=` `>=`
6. `==` `!=`
7. `&&`
8. `\|\|`
9. `=` `+=` `-=` `*=` `/=` `%=` (da direita para a esquerda)
10. `if ... else` (expressão condicional)

### Exemplo

```fibonacci
let resultado = (10 + 5) * 2 - 8 / 4;  // 28
let valido = idade >= 18 && tem_documento;
```

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `operandos devem ter o mesmo tipo` | `i32 + i64` | Converta um dos operandos |
| `operadores lógicos exigem booleanos` | `1 && 2` | Use comparações: `1 == 1 && 2 == 2` |

---

## 4.3 Controle de fluxo

### `if` / `else if` / `else`

O `if` pode ser usado como **expressão** (retorna um valor):

```fibonacci
let status = if nota >= 70 { "aprovado" } else { "reprovado" };
```

Como comando:

```fibonacci
if idade >= 18 {
    print("maior de idade\n");
} else if idade >= 12 {
    print("adolescente\n");
} else {
    print("criança\n");
}
```

### `while`

```fibonacci
let mut i: i32 = 0;
while i < 5 {
    print(i);
    print("\n");
    i = i + 1;
}
```

### `loop` (infinito)

```fibonacci
loop {
    if sair {
        break;
    }
    processar();
}
```

### `match` (pattern matching)

```fibonacci
let dia = 3;
let nome_dia = match dia {
    1 => "segunda",
    2 => "terca",
    3 => "quarta",
    4 => "quinta",
    5 => "sexta",
    6 => "sabado",
    7 => "domingo",
    _ => "invalido",
};
```

Match com enums:

```fibonacci
match resultado {
    Resultado::Sucesso(valor) => print(valor),
    Resultado::Falha(mensagem) => print("erro: " + mensagem),
}
```

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `condição deve ser booleana` | `if 1 { }` | Use `if 1 == 1 { }` |
| `ramos devem retornar o mesmo tipo` | `if x { 1 } else { "texto" }` | Unifique os tipos dos ramos |
| `match não é exaustivo` | Falta cobrir alguma variante do enum | Adicione `_ =>` ou todas as variantes |

---

## 4.4 Funções

### Sintaxe

```fibonacci
[pub] [async] fn nome(param1: tipo1, param2: tipo2): tipo_retorno {
    // corpo
    return valor;
}
```

- O tipo de retorno é opcional; se omitido, infere `Unit`.
- `return` é opcional se o corpo for uma expressão final (bloco de expressão).

### Exemplo

```fibonacci
fn somar(a: i32, b: i32): i32 {
    return a + b;
}

fn saudacao(nome: string): string {
    return "Olá, " + nome + "!";
}

fn main(): Unit {
    print(somar(10, 20));
    print("\n");
}
```

### Funções assíncronas

Uma `async fn` chamada cria uma **corrotina** e devolve um `Futuro`; `await`
espera o resultado. A corrotina completa no próximo ponto de bloqueio
(`await`, `recv` ou `dormir` — este pausa o programa inteiro, modelo
cooperativo). Detalhes e exemplos na seção 4.9.

```fibonacci
async fn buscar(id: i32): string {
    return "item_" + inteiro_para_string(id);
}

fn main(): Unit {
    let f = buscar(7);   // cria a corrotina
    let r = await f;     // espera e obtém o resultado
    print(r);            // "item_7"
}
```

### Closures (lambdas — v0.21.0; async na v0.29.0)

Função anônima `fn(params): tipo { corpo }` como expressão (v0.21.0).
Closures capturam variáveis locais da função envolvente **por referência**
(células compartilhadas): dois closures sobre a mesma variável compartilham
estado, e a closure **sobrevive ao frame** que a criou (a célula vive no
heap — padrão fábrica funciona).

```fibonacci
fn contador(): fn(): i32 {
    let n = 0;                      // capturada por referência
    return fn(): i32 {
        n = n + 1;                  // escrita atravessa a célula compartilhada
        return n;
    };
}

fn main(): Unit {
    let c = contador();
    print(c());   // 1
    print("\n");
    print(c());   // 2 — o estado sobreviveu ao fim de `contador`
    print("\n");
}
```

- **Tipos de função**: `fn(i32): i32` em parâmetros e retornos
  (funções de ordem superior).
- **Aninhamento**: lambda dentro de lambda alcança variáveis da função
  envolvente (a captura intermediária é re-exportada); `let` dentro do
  lambda declara variável própria (sombra a externa).
- **Erros** dentro de closure chamada sob `try/handle` são capturados
  (unwinding entre frames).
- Suporte nos dois backends (VM desde a v0.21.0; nativo desde a v0.22.0 —
  célula de captura no heap compartilhada entre closures).
- **Chamadas** (v0.27.0, nos dois backends): por variável (`f(x)`),
  imediata (`(fn(): i32 { return 1; })()`), por índice/expressão
  (`fs[0]()`) e por campo de struct (`let c = p.f; c()` — structs aceitam
  campos `fn(...)`).
- **Recursão via closure** (v0.27.0): `let f = fn(n: i32): i32 { ...
  f(n-1) ... }` funciona — a variável é pré-registrada (célula) antes do
  inicializador, então a closure captura a si mesma por referência.
- **Inferência de retorno sem anotação** (v0.28.0): `let f = fn(n) {
  ... return f(n-1) + 1; }` infere o retorno (i32 → i64 → f64 → bool →
  char → string, por pontos fixos no type checker; espelho sintático no
  nativo). Corpos ambíguos (mistos) pedem anotação.
- **Campo-método** (v0.28.0): `p.f()` chama o campo closure `f` do struct
  (equivalente a `let c = p.f; c()`).
- **Closures atravessam `spawn`** (v0.28.0): portáveis nos dois backends
  (VM: capturas `Arc<Mutex>` + chunk clonado; nativo: heap compartilhado) —
  células compartilhadas entre isolates são seguras (use com critério;
  canais seguem o caminho recomendado).
- **Closures async** (v0.29.0): `async fn(params): tipo { corpo }` como
  expressão — a chamada cria corrotina + futuro e o `await` desempacota o
  valor, como numa `async fn` nomeada; fire-and-forget é drenado pelo
  escalonador:

  ```fibonacci
  let f = async fn(x: i32): i32 { return x * 2; };
  let r = await f(21);   // 42
  ```

- **Limitações**: no nativo, closure async **sem rastreamento estático**
  (fluindo por parâmetro/expressão) cai no caminho síncrono — o corpo roda
  na hora, sem futuro (a VM despacha em runtime); no `spawn`, o nativo
  chama a closure async de forma síncrona no isolate. A chamada imediata/por
  expressão com callee não-literal devolve o resultado como inteiro no
  nativo (a VM despacha dinamicamente) — use literais de closure (tipo
  anotado) ou variável; aritmética mista int×float não é suportada no
  nativo (limitação pré-existente — a VM promove).

### Arrays

Arrays são coleções ordenadas de elementos do mesmo tipo:

```fibonacci
let numeros = [10, 20, 30, 40, 50];
print(numeros[0]);  // 10
print(numeros[3]);  // 40
```

O índice começa em 0. Acesse elementos com `array[indice]`.

### Conversões de tipo

```fibonacci
let n = string_para_inteiro("42");  // 42 (i64)
let s = inteiro_para_string(100);   // "100" (string)
```

`string_para_inteiro` retorna `null` se a string não for um número válido.

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `tipo de retorno não corresponde` | Função declara retorno `i32` mas não retorna inteiro | Adicione `return valor;` ou expressão final |
| `número incorreto de argumentos` | Chamar com mais/menos parâmetros | Ajuste a chamada ou a assinatura |

---

## 4.5 Tipos definidos pelo usuário

### `struct`

```fibonacci
struct Ponto {
    x: i32,
    y: i32,
}

let p = Ponto { x: 3, y: 4 };
print(p.x);
```

### `enum`

```fibonacci
enum Resultado {
    Sucesso(i32),
    Falha(string),
}

let r = Resultado::Sucesso(200);
```

### `type` (apelido)

```fibonacci
type Identificador = i32;
type Nome = string;

let id: Identificador = 42;
```

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `estrutura não declarada` | Usar `Ponto` sem definir `struct` | Defina `struct Ponto { ... }` antes do uso |
| `variante não existe` | `Resultado::Invalido` sem definir no enum | Adicione a variante ao `enum` |

---

## 4.6 Genéricos

Genéricos permitem escrever código reutilizável para diferentes tipos.

```fibonacci
struct Caixa<T> {
    conteudo: T,
}

fn embrulhar<T>(valor: T): Caixa<T> {
    return Caixa { conteudo: valor };
}

fn main(): Unit {
    let inteiro = embrulhar(42);       // Caixa<i32>
    let texto = embrulhar("ola");      // Caixa<string>
}
```

Genéricos também funcionam em `enum`, `fn` e `trait`.

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `tipo genérico não pode ser inferido` | `Caixa` sem tipo concreto | Especifique: `let c: Caixa<i32> = ...` |

---

## 4.7 Módulos

Cada arquivo `.fib` é um módulo. A declaração `package` nomeia o pacote.

```fibonacci
// arquivo: src/utilitario.fib
package meu_projeto;

pub fn duplicar(x: i32): i32 {
    return x * 2;
}
```

```fibonacci
// arquivo: src/main.fib
package meu_projeto;

import utilitario;

fn main(): Unit {
    print(utilitario::duplicar(21));
    print("\n");
    print(duplicar(10)); // `import utilitario;` também importa os símbolos públicos
    print("\n");
}
```

### Visibilidade

- Sem `pub`: privado ao módulo (não pode ser importado).
- Com `pub`: visível para qualquer módulo que importe o arquivo.
- Constantes literais `pub const` são inlinadas no importador e funcionam na
  VM e no backend nativo.

### Importação

```fibonacci
import modulo;                              // namespace + todos os símbolos públicos
import modulo as apelido;                   // apenas o namespace `apelido`
from modulo import { funcao, tipo };        // símbolos específicos (não qualificados)
from modulo import { funcao as f };         // com renomeação local
import "src/subpasta/arquivo.fib";          // caminho literal relativo
import utils.matematica;                    // ponto → diretório (utils/matematica.fib)
```

O acesso qualificado usa `::` (`modulo::funcao(...)`, `apelido::funcao(...)`)
ou `.` (`modulo.funcao(...)`). Os caminhos são resolvidos em relação ao
arquivo que contém o `import` e, em seguida, à raiz do projeto (diretório de
`lume.toml` ou do arquivo de entrada).

### Compilação incremental

`fib run`, `fib build` e `fib build-native` mantêm cache persistente em
`.fib_cache/v1`: ao alterar um módulo, apenas ele e os módulos que dependem
dele são reprocessados; se nenhum arquivo do grafo mudou, o artefato compilado
é reutilizado diretamente. Use `--no-cache` para forçar uma compilação limpa.

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `módulo não encontrado` | `import inexistente` | Verifique o nome do arquivo e o diretório |
| `símbolo não é público` | Usar função sem `pub` de outro módulo | Adicione `pub` à declaração |
| `ciclo de importação detectado` | `a.fib` importa `b.fib` e vice-versa | Remova a dependência circular |
| `conflito de símbolo` | Dois `import` expõem o mesmo nome | Use `import ... as ...` ou `from ... import` |

---

## 4.8 Tratamento de erros

Na v0.8.0, erros em fibonacci são **exceções em runtime capturadas por
`try/handle`**. Não há tipo `Result<T, E>` em runtime (a gramática prevê, a VM
ainda não implementa — ver `05-referencia-tecnica.md`). O modelo que funciona
de verdade é testado em `tests/concorrencia_integracao.rs`.

### `try` / `handle`

```fibonacci
try {
    let arr = [1, 2, 3];
    print(arr[10]);              // erro em runtime: fora dos limites
} handle e => {
    print("erro capturado: ");
    print(e);                    // `e` é vinculado à mensagem do erro (string)
    print("\n");
}
print("o programa continua\n");
```

- `handle e => { ... }`: `e` recebe a mensagem do erro (tipo `string`)
- `handle _ => { ... }`: curinga, descarta a mensagem
- Blocos `try` aninhados: o handler mais interno captura primeiro
- `try { ... } else { ... }` sem `handle`: o `else` roda quando ocorre erro
- Sem handler, o erro encerra o programa com a mensagem original

**Erros capturáveis hoje**: índice de array/string fora dos limites, divisão por
zero e erros de tipo em runtime (aritmética com não-numéricos etc.).

**Captura entre frames (desde a v0.20.0)**: erros atravessam frames — um erro
dentro de função chamada pelo `try` é capturado pelo handler do frame
chamador (o handler mais próximo vence; na VM o unwind desempilha frames, no
nativo `_fib_error` percorre a cadeia de `rbp`). `try/handle` é gerado em
código nativo desde a v0.12.0. Erro sem handler em lugar nenhum encerra o
programa com a mensagem no stderr (código 1). **Corrotinas são fronteiras**:
erro não capturado dentro de corrotina é erro do programa.

### Operador `?` (propagação)

`?` sobre um valor `Null` levanta um **erro capturável** por `try/handle`;
sobre valor não-nulo, o valor passa sem alteração:

```fibonacci
try {
    let n = string_para_inteiro("abc")?;   // retorna Null -> erro capturável
    print(n);
} handle e => {
    print(e);   // "valor nulo propagado com '?'"
}
```

### Planejado (não implementado)

Os tipos `Result<T, E>` (`Ok`/`Err`) e `Option<T>` (`Some`/`None`) com propagação
tipada fazem parte do desenho da linguagem, mas a VM ainda não os implementa.
Até lá, use `try/handle` + `?` + `null`.

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `valor nulo propagado com '?'` | `?` sobre valor `Null` | Envolva com `try/handle` ou valide antes |

---

## 4.9 Concorrência

fibonacci usa **corrotinas** (`async`/`await`) e **canais** (`canal_novo`, `send`, `recv`)
no modelo CSP. Tudo isso é executado de verdade pela VM (`fib run`), com escalonamento
cooperaativo: cada corrotina roda até bloquear (em um `await` ou em um canal vazio).

> **Nota (v0.8.0):** a sintaxe desta seção reflete a implementação real e verificada
> por testes automatizados (`tests/concorrencia_integracao.rs`). Versões anteriores
> documentavam `Chan<T>::new()`, blocos `async {}` e `dormir()`, que **não existem**
> no compilador — use as construções abaixo.

### Corrotinas (`async fn`)

Uma `async fn` chamada **não executa imediatamente**: ela cria uma corrotina e devolve
um `Futuro`. Use `await` para esperar o resultado:

```fibonacci
async fn tarefa(id: i32): i32 {
    return id * 2;
}

fn main(): Unit {
    let f = tarefa(21);   // f é um Futuro; a corrotina foi enfileirada
    let r = await f;      // suspende main até a corrotina terminar
    print(r);             // 42
    print("\n");
}
```

Também é possível esperar direto na chamada:

```fibonacci
let r = await tarefa(5);  // 10
```

**Como o escalonamento funciona:** a corrotina só executa quando quem a chamou bloqueia
(no `await`) ou termina. Corrotinas pendentes sem `await` são executadas antes do
programa encerrar (fire-and-forget), na ordem de enfileiramento.

**Paralelismo no nativo (v0.30.0):** corrotinas de nível main desenfileiram de uma
fila global — worker 0 é a própria main thread e **3 workers extras** (threads do SO)
as executam **em núcleos distintos**. Corrotinas fire-and-forget progridem enquanto
a main continua o corpo; o `await` de um futuro já concluído retorna na hora. A VM
segue cooperativa (uma corrotina por vez — determinismo). Como em Go, corrotinas
paralelas que compartilham células mutáveis são responsabilidade do programador —
comunique-se por canais/futuros; `print` de tarefas paralelas entrelaça na ordem de
execução (para saída determinística, some os resultados e imprima um valor só).

**Limitações conhecidas (v0.8.0):**
- Não existe `dormir()`/sleep nativo — corrotinas completam instantaneamente;
  o interleaving só acontece em pontos de bloqueio (`await` e canais vazios).
- `await` dentro de `fn` normal (não async) compila, mas o valor retornado pela
  corrotina só chega se o frame atual bloquear/desbloquear corretamente; o padrão
  suportado é `await` em `fn main` ou em outra `async fn`.

### Canais (`canal_novo`, `send`, `recv`)

```fibonacci
fn main(): Unit {
    let c = canal_novo();   // canal síncrono (sem buffer)
    send(c, 7);             // envia 7 (bufferiza se ninguém estiver recebendo)
    let v = recv(c);        // recebe 7; se o canal estiver vazio, suspende
    print(v);               // 7
    print("\n");
}
```

Semântica CSP simplificada implementada na VM:
- `send(c, v)`: se há um receptor **bloqueado** em `c`, entrega o valor direto a ele
  (rendezvous) e o receptor retoma com o valor; senão, o valor fica no buffer.
- `recv(c)`: se há valor no buffer, retorna; se o canal está vazio, **suspende** a
  corrotina atual até alguém enviar.

### Produtor–consumidor (exemplo completo e testado)

```fibonacci
package exemplo;

async fn produtor(c: Chan<i32>): Unit {
    send(c, 10);
    send(c, 20);
    send(c, 30);
}

fn main(): Unit {
    let c = canal_novo();
    let p = produtor(c);      // corrotina produtora
    let v1 = recv(c);         // 10
    let v2 = recv(c);         // 20
    let v3 = recv(c);         // 30
    let fim = await p;        // espera o produtor terminar
    print("concluído\n");
}
```

Saída verificada: `v1=10`, `v2=20`, `v3=30` e `concluído` (teste
`produtor_consumidor_com_corrotina` em `tests/concorrencia_integracao.rs`).

**Limitações conhecidas (v0.8.0):** canais são sempre síncronos (`canal_novo()` sem
argumentos); o tipo do valor recebido é dinâmico (`recv` é tipado como `Unit` pelo
verificador, mas o valor em runtime é o que foi enviado).

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `await fora de função async` | Usar `await` em `fn` normal | Declare `async fn` |
| `canal bloqueado` | `recv` em canal vazio sem remetente | Garanta que alguém faça `send` antes |

### Paralelismo real (isolates — v0.23.0 na VM, v0.24.0 no nativo, join tipado na v0.25.0, corrotinas no isolate na v0.26.0, closures portáveis na v0.28.0)

Corrotinas são cooperativas (uma roda por vez). Para paralelismo de verdade
(múltiplos núcleos), a linguagem tem **isolates**: `spawn nome(args)` roda a
função nomeada em um novo isolate (thread + instância própria de VM — modelo
Erlang/Web Workers, sem compartilhamento de memória) e devolve um
identificador; `join(h)` espera o isolate e devolve seu resultado.

```fibonacci
fn dobra(x: i32): i32 {
    return x * 2;
}

fn main(): Unit {
    let h1 = spawn dobra(21);   // isolate em uma thread
    let h2 = spawn dobra(21);   // outro isolate, em paralelo
    print(join(h1));            // 42
    print(" ");
    print(join(h2));            // 42
    print("\n");
}
```

- **Comunicação só por canais** (message passing — modelo seguro): `Canal` é
  portável entre isolates (ids no registro compartilhado); `recv` entre
  isolates bloqueia a thread (Condvar) — corrotinas locais mantêm a
  semântica de suspensão.
- **Erros**: falha dentro do isolate vira erro de execução no `join` —
  capturável com `try/handle`.
- **Argumentos portáveis**: escalares, texto, array/struct de portáveis,
  canais e **closures** (desde a v0.28.0 — capturas `Arc<Mutex>` na VM,
  heap compartilhado no nativo). Células soltas e futuros pertencem ao
  isolate de origem (erro claro).
- **Join tipado (v0.25.0)**: quando o handle é rastreado — `let h =
  spawn f(...)` (ou `join(spawn f())` direto) — `join(h)` devolve o
  resultado com o **tipo de retorno de `f`**: aritmética e impressão com o
  tipo certo nos dois backends. Handle que passa por variável não
  rastreada (ex.: parâmetro de função) cai no tipo dinâmico (VM)/inteiro
  (nativo).

```fibonacci
fn sauda(): string { return "olá, isolate"; }
fn meta(): f64 { return 2.5; }

fn main(): Unit {
    let h1 = spawn sauda();
    print(join(h1));          // olá, isolate — string
    print("\n");
    let h2 = spawn meta();
    print(join(h2) + 0.5);    // 3 — aritmética com o tipo do retorno
    print("\n");
}
```
- **Interleaving não é determinístico** — use `join`/rendezvous de canal
  para saída determinística.
- **Nos dois backends** (v0.24.0): a VM roda o isolate em uma thread com
  instância própria de VM; o nativo roda em uma thread do SO (`clone` no
  Linux, `pthread_create` no macOS) com pilha de 1 MiB — canais
  compartilhados nos dois (na VM via registro `Arc<Mutex>` + Condvar; no
  nativo via buffer sob spinlock). Isolates podem criar isolates (aninhado),
  mas `spawn` referencia função nomeada (não closures).
- **Corrotinas dentro de isolate (v0.26.0)**: cada isolate tem o
  PRÓPRIO escalonador — `async/await` funciona dentro do alvo de `spawn`, e
  corrotinas fire-and-forget são drenadas antes de o isolate concluir. O
  rendezvous de canal (`send`→receptor suspenso) só existe entre corrotinas
  do MESMO escalonador: entre isolates, mensagens vão ao buffer (o receptor
  encontra em polling/suspensão local).
- **Pool de corrotinas paralelas (v0.30.0, só nativo)**: além dos isolates
  (paralelismo de núcleo via `spawn`), corrotinas de nível main rodam num
  pool — worker 0 é a própria main thread (wait-loop) e 3 workers
  (`clone` com `CLONE_THREAD` no Linux / `pthread_create` no macOS)
  desenfileiram da mesma fila global e as executam em paralelo. Tabela de
  futuros do main compartilhada (spinlock); wakes do fluxo principal por
  slot dedicado (o contexto da main só retoma na thread do main). Corrotinas
  dentro de isolates mantêm o escalonador local. A VM permanece cooperativa
  (determinística) — testes estritos de paralelismo usam padrões
  determinísticos (somas, cadeias de `await`, canal FIFO de produtor
  único). Contrato Go: células mutáveis compartilhadas entre corrotinas
  paralelas são responsabilidade do programador.
- **Limitações do nativo** (erro de compilação claro quando violadas): o
  retorno do alvo pode ser escalar (inteiro/bool/char/f64), string ou Unit
  (struct/array dão erro claro); no máximo 6 argumentos
  inteiros/ponteiro + 8 flutuantes; alvo não pode ser
  `async`/externa/variádica; Windows (PE) ainda não suportado. Pilhas de
  isolate não são devolvidas ao término e `join` com handle inválido é
  comportamento indefinido. O join tipado exige handle rastreado
  (`let h = spawn f(...)` ou `join(spawn f())`); handle não rastreado
  devolve inteiro.
