# Referência em Python do programa fibonacci.fib
# Linguagem Fibonacci v0.5.3


def fib_iterativo(n: int) -> int:
    """Fibonacci iterativo: O(n) tempo, O(1) espaco."""
    if n <= 0:
        return 0
    if n == 1:
        return 1
    anterior, atual = 0, 1
    for _ in range(2, n + 1):
        anterior, atual = atual, anterior + atual
    return atual


def fib_recursivo(n: int) -> int:
    """Fibonacci recursivo simples: O(2^n) tempo (didatico)."""
    if n <= 0:
        return 0
    if n == 1:
        return 1
    return fib_recursivo(n - 1) + fib_recursivo(n - 2)


def main() -> None:
    print("========================================")
    print("  SEQUÊNCIA DE FIBONACCI")
    print("  Linguagem Fibonacci v0.5.3")
    print("========================================")

    try:
        n = int(input("  Digite a posição n: "))
    except ValueError:
        print("\n  Posição inválida! Use um número inteiro >= 0.\n")
        return

    if n < 0:
        print("\n  Posição inválida! Use n >= 0.\n")
        return

    print("\n  Resultado (iterativo):")
    print(f"  F({n}) = {fib_iterativo(n)}")

    print("\n  Sequência de F(0) até F({}):".format(n))
    print("========================================")
    for i in range(n + 1):
        print(f"  F({i}) = {fib_iterativo(i)}")
    print("========================================")

    print("\n  Resultado (recursivo) de F({}) = {}".format(n, fib_recursivo(n)))
    print("========================================")
    print("  Fim do programa Fibonacci.")
    print("========================================")


if __name__ == "__main__":
    main()
