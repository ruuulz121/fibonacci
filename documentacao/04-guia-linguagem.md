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

```fibonacci
async fn buscar(id: i32): string {
    await dormir(100);
    return "item_" + id;
}
```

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
}
```

### Visibilidade

- Sem `pub`: privado ao módulo.
- Com `pub`: visível para outros módulos do mesmo pacote e para quem importar o pacote.

### Importação

```fibonacci
import modulo;                              // importa tudo visível
from modulo import { funcao, tipo };        // importa símbolos específicos
import modulo as apelido;                   // importa com apelido
```

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `módulo não encontrado` | `import inexistente` | Verifique o nome do arquivo e o `package` |
| `símbolo não é público` | Usar função sem `pub` de outro módulo | Adicione `pub` à declaração |

---

## 4.8 Tratamento de erros

Erros são valores explícitos, não exceções ocultas.

### `Result<T, E>`

```fibonacci
enum Result<T, E> {
    Ok(T),
    Err(E),
}
```

### Operador `?`

Propaga o erro automaticamente:

```fibonacci
fn dividir(a: i32, b: i32): Result<i32, string> {
    if b == 0 {
        return Result::Err("divisao por zero");
    }
    return Result::Ok(a / b);
}

fn principal(): Result<i32, string> {
    let resultado = dividir(10, 2)?;  // se der Err, retorna imediatamente
    return Ok(resultado);
}
```

### `try` / `handle` / `else`

Tratamento local de erros:

```fibonacci
try {
    let item = buscar_item(5)?;
    print(item);
} handle Err(e) => {
    print("erro capturado: ");
    print(e);
} else {
    print("nenhum erro");
}
```

### `Option<T>`

```fibonacci
enum Option<T> {
    Some(T),
    None,
}
```

O operador `?` também funciona com `Option`: se for `None`, propaga `None`.

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `? usado em tipo não-Result/Option` | `let x = valor?;` onde `valor` é `i32` | Use `?` apenas em `Result<T, E>` ou `Option<T>` |
| `erro não tratado` | Função retorna `Result` mas chamador ignora | Use `?`, `try/handle` ou faça match no `Result` |

---

## 4.9 Concorrência

fibonacci usa **corrotinas** (`async`/`await`) e **canais** (`Chan<T>`) no modelo CSP.

### Corrotinas

```fibonacci
async fn tarefa(id: i32): string {
    await dormir(id * 50);
    return "tarefa " + id + " pronta";
}
```

Lançar uma corrotina:

```fibonacci
async {
    let resultado = await tarefa(1);
    print(resultado);
    print("\n");
}
```

### Canais

```fibonacci
let canal = Chan<string>::new();

async {
    send(canal, "mensagem");
}

let recebido = recv(canal);  // suspende se o canal estiver vazio
print(recebido);
print("\n");
```

### Exemplo completo

```fibonacci
package exemplo;

async fn trabalhador(id: i32, canal: Chan<string>): Unit {
    await dormir(id * 100);
    send(canal, "trabalhador " + id + " terminou");
}

fn main(): Unit {
    let canal = Chan<string>::new();

    async { trabalhador(1, canal); };
    async { trabalhador(2, canal); };

    let mut recebidos: i32 = 0;
    while recebidos < 2 {
        let msg = recv(canal);
        print(msg);
        print("\n");
        recebidos = recebidos + 1;
    }
}
```

### Erros comuns

| Erro | Causa | Solução |
|------|-------|---------|
| `await fora de função async` | Usar `await` em `fn` normal | Declare `async fn` |
| `canal bloqueado` | `recv` em canal vazio sem remetente | Garanta que alguém faça `send` antes |
