# Linguagem Fibonacci — Programa de Sequência de Fibonacci

Este repositório contém a implementação do clássico algoritmo de **Fibonacci** na linguagem de programação **Fibonacci** (extensão `.fib`, versão 0.5.3), uma linguagem desenvolvida do zero para aplicações e sistemas de grande porte.

## Estrutura

```
fibonacci.fib   # Programa principal em linguagem Fibonacci
fibonacci.py    # Referência equivalente em Python
README.md       # Este arquivo
```

## O programa `fibonacci.fib` faz:

1. Lê uma posição `n` do usuário.
2. Calcula `F(n)` usando a abordagem **iterativa** (O(n)).
3. Imprime toda a sequência de `F(0)` até `F(n)`.
4. Calcula `F(n)` usando a abordagem **recursiva** (O(2^n), didática).

## Funcionalidades da linguagem demonstradas

- `fn` para definição de funções
- `let` / `let mut` para variáveis imutáveis e mutáveis
- Tipos `i64`, `string`, `Unit`
- Estruturas `if / else if / else` e `while`
- Entrada/saída com `print`, `println`, `ler_linha()`, `string_para_inteiro()`
- Recursividade

## Exemplo de execução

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

## Referência em Python (`fibonacci.py`)

Incluído para comparação e testes rápidos fora da linguagem Fibonacci.

## Licença

Livre para estudo e modificação.
