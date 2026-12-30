# 3. Primeiros passos

Nesta seção você vai escrever seu primeiro programa em fibonacci e criar um pequeno projeto com módulos.

## 3.1 "Olá, mundo"

Crie um arquivo chamado `ola.fib`:

```fibonacci
package ola;

fn main(): Unit {
    print("Olá, mundo!\n");
}
```

Execute com:

```bash
fib run ola.fib
```

Saída:

```
Olá, mundo!
```

### Explicação linha a linha

- `package ola;` — declara o pacote ao qual este módulo pertence. Obrigatório em todo arquivo `.fib`.
- `fn main(): Unit { ... }` — define a função ponto de entrada. `main` não recebe parâmetros e retorna `Unit` (tipo vazio, semelhante a `void`).
- `print("Olá, mundo!\n");` — chama a função nativa `print` do módulo `io` para escrever no terminal.

## 3.2 Um pequeno projeto: calculadora de fatorial

Vamos criar um projeto com dois módulos: `matematica` (cálculo) e `main` (ponto de entrada).

Estrutura:

```
meu_projeto/
├── lume.toml
└── src/
    ├── main.fib
    └── matematica.fib
```

### Passo 1: criar o projeto

```bash
fib new meu_projeto
```

Isso gera `lume.toml` e `src/main.fib`.

### Passo 2: editar `src/matematica.fib`

```fibonacci
package meu_projeto;

pub fn fatorial(n: i32): i32 {
    if n <= 1 {
        return 1;
    }
    return n * fatorial(n - 1);
}
```

### Passo 3: editar `src/main.fib`

```fibonacci
package meu_projeto;

import matematica;

fn main(): Unit {
    let numero: i32 = 5;
    let resultado = matematica::fatorial(numero);
    print("Fatorial de ");
    print(numero);
    print(" é ");
    print(resultado);
    print("\n");
}
```

### Passo 4: executar

```bash
fib run src/main.fib
```

Saída:

```
Fatorial de 5 é 120
```

### O que aprendemos

- `import` traz símbolos de outro módulo do mesmo pacote.
- `pub` torna uma função visível fora do módulo onde foi definida.
- Funções podem ser recursivas.
- Variáveis são imutáveis por padrão (`let numero`), não precisamos de `mut` aqui porque não reatribuímos.

## 3.3 Executando testes

Crie `src/testes/teste_fatorial.fib`:

```fibonacci
package meu_projeto.teste;

import test;

fn test_fatorial_de_zero(): Unit {
    let resultado = matematica::fatorial(0);
    test::assert_igual(resultado, 1);
}

fn test_fatorial_de_cinco(): Unit {
    let resultado = matematica::fatorial(5);
    test::assert_igual(resultado, 120);
}

fn main(): Unit {
    test_fatorial_de_zero();
    test_fatorial_de_cinco();
    print("Todos os testes passaram.\n");
}
```

Execute:

```bash
fib test src/testes/teste_fatorial.fib
```
