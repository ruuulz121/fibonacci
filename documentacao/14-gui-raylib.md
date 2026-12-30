# 14. Interface gráfica com raylib

Este documento explica como usar a biblioteca **raylib** para criar interfaces gráficas e aplicações 2D na linguagem fibonacci, através de bindings `extern "C"`.

## 14.1 Sobre a raylib

A raylib é uma biblioteca C simples e fácil de usar para programação de gráficos 2D, criação de janelas, tratamento de input, áudio e muito mais. É ideal para protótipos, jogos simples e ferramentas gráficas.

- Site oficial: https://www.raylib.com/
- Licença: zlib/libpng (permissiva)
- Linkagem: biblioteca compartilhada `libraylib.so` (Linux), `raylib.dll` (Windows), `libraylib.dylib` (macOS)

## 14.2 Como usar

### No código fonte

Declare as funções raylib com `extern "C"` e chame normalmente:

```fibonacci
extern "C" {
    fn InitWindow(largura: i32, altura: i32, titulo: *const u8): void;
    fn CloseWindow(): void;
    fn WindowShouldClose(): bool;
    fn SetTargetFPS(fps: i32): void;
    fn BeginDrawing(): void;
    fn EndDrawing(): void;
    fn ClearBackground(cor: i32): void;
    fn DrawRectangle(x: i32, y: i32, largura: i32, altura: i32, cor: i32): void;
    fn DrawCircle(x: i32, y: i32, raio: f64, cor: i32): void;
    fn DrawText(texto: *const u8, x: i32, y: i32, tamanho: i32, cor: i32): void;
}

const RAYWHITE: i32 = 0xF5F5F5FF;
const BLACK: i32 = 0x000000FF;
const RED: i32 = 0xFF0000FF;

fn main(): Unit {
    InitWindow(800, 450, "Exemplo raylib");
    SetTargetFPS(60);

    while !WindowShouldClose() {
        BeginDrawing();
        ClearBackground(RAYWHITE);
        DrawText("Ola, raylib!", 190, 200, 20, BLACK);
        EndDrawing();
    }

    CloseWindow();
}
```

### Compilação nativa

O código nativo emite ELF/Mach-O/PE com símbolos `extern "C"` não resolvidos. O carregador do sistema alvo deve resolver os símbolos da `libraylib`.

```bash
# Linux x86_64
fib build-native exemplo.fib -o exemplo --target x86_64-linux
# Executar em Linux com libraylib instalada:
#   LD_LIBRARY_PATH=/caminho/da/raylib ./exemplo

# macOS x86_64
fib build-native exemplo.fib -o exemplo --target x86_64-macos

# Windows x86_64
fib build-native exemplo.fib -o exemplo.exe --target x86_64-windows
```

> **Nota:** Neste ambiente de desenvolvimento (macOS), não é possível executar diretamente binários Linux ELF ou Windows PE. A validação é feita estruturalmente. Teste em cada plataforma alvo.

## 14.3 Exemplos práticos

### Exemplo 1: Janela com desenho

`exemplos/raylib_janela.fib`:

```fibonacci
package raylib_janela;

extern "C" {
    fn InitWindow(largura: i32, altura: i32, titulo: *const u8): void;
    fn CloseWindow(): void;
    fn WindowShouldClose(): bool;
    fn SetTargetFPS(fps: i32): void;
    fn BeginDrawing(): void;
    fn EndDrawing(): void;
    fn ClearBackground(cor: i32): void;
    fn DrawText(texto: *const u8, x: i32, y: i32, tamanho: i32, cor: i32): void;
    fn DrawRectangle(x: i32, y: i32, largura: i32, altura: i32, cor: i32): void;
    fn DrawCircle(x: i32, y: i32, raio: f64, cor: i32): void;
}

const RAYWHITE: i32 = 0xF5F5F5FF;
const BLACK: i32 = 0x000000FF;
const RED: i32 = 0xFF0000FF;
const BLUE: i32 = 0x0000FFFF;
const YELLOW: i32 = 0xFFD900FF;

fn main(): Unit {
    InitWindow(800, 450, "Janela raylib - fibonacci");
    SetTargetFPS(60);

    while !WindowShouldClose() {
        BeginDrawing();
        ClearBackground(RAYWHITE);

        DrawText("Ola, raylib!", 190, 200, 20, BLACK);
        DrawRectangle(200, 240, 100, 100, RED);
        DrawCircle(400, 250, 40, BLUE);

        EndDrawing();
    }

    CloseWindow();
}
```

### Exemplo 2: Input do teclado

```fibonacci
extern "C" {
    fn InitWindow(largura: i32, altura: i32, titulo: *const u8): void;
    fn CloseWindow(): void;
    fn WindowShouldClose(): bool;
    fn SetTargetFPS(fps: i32): void;
    fn BeginDrawing(): void;
    fn EndDrawing(): void;
    fn ClearBackground(cor: i32): void;
    fn DrawText(texto: *const u8, x: i32, y: i32, tamanho: i32, cor: i32): void;
    fn IsKeyPressed(tecla: i32): bool;
}

const RAYWHITE: i32 = 0xF5F5F5FF;
const BLACK: i32 = 0x000000FF;
const KEY_SPACE: i32 = 32;
const KEY_ESCAPE: i32 = 256;

fn main(): Unit {
    InitWindow(600, 400, "Input teclado");
    SetTargetFPS(60);

    let x: i32 = 300;

    while !WindowShouldClose() {
        if IsKeyPressed(KEY_LEFT) {
            x = x - 10;
        }
        if IsKeyPressed(KEY_RIGHT) {
            x = x + 10;
        }

        BeginDrawing();
        ClearBackground(RAYWHITE);
        DrawText("Use as setas para mover", 180, 180, 20, BLACK);
        DrawRectangle(x, 200, 40, 40, BLACK);
        EndDrawing();
    }

    CloseWindow();
}
```

> **Nota:** Os códigos de tecla acima (KEY_LEFT, KEY_RIGHT) são valores da raylib. Você pode usar os valores numéricos diretamente ou definir constantes.

## 14.4 Limitações

- **Linkagem:** Atualmente o compilador nativo gera símbolos `extern "C"` não resolvidos. O carregador dinâmico do sistema alvo deve resolver `libraylib`. Não há suporte ainda a opções `-l`/`-L` para especificar bibliotecas adicionais.
- **Structs:** Tipos C como `Color`, `Vector2`, `Rectangle` são structs por valor. Neste momento o FFI não suporta passar structs por valor diretamente. Use valores inteiros empacotados (ex: cor como `0xRRGGBBAA`).
- **Strings:** Strings da fibonacci são passadas como `const char *` (terminado em NUL). Isso funciona para títulos de janela e texto.
- **Execução:** Binários nativos gerados em macOS não executam em Linux/Windows e vice-versa. Teste no alvo de destino.

## 14.5 Próximos passos

- Adicionar suporte a structs C por valor no FFI (para `Color`, `Vector2`, etc.)
- Adicionar bindings para mais funções raylib (áudio, texturas, shaders, 3D)
- Criar módulo `raylib` encapsulado na biblioteca padrão para facilitar o uso
- Suporte a callbacks (ex: callbacks de janela)
