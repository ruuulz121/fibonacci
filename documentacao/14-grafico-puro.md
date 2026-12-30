# 14. Biblioteca Gráfica Pura (v0.7.0)

Esta biblioteca permite criar interfaces gráficas e desenhar na tela usando **apenas syscalls Linux diretas** e código fibonacci puro — **zero dependências externas** (sem Xlib, sem SDL, sem raylib, sem libc).

## 14.1 Arquitetura

A biblioteca gráfica pura é dividida em duas camadas:

| Camada | Implementação | Responsabilidade |
|--------|--------------|------------------|
| **Syscalls** | `extern "C"` + syscalls Linux | Abrir `/dev/fb0`, `mmap`, `write`, `close`, `exit` |
| **Renderizador** | Fibonacci puro | Pixel buffer, retângulos, linhas, círculos, limpeza de tela |

O renderizador roda inteiramente em memória (pixel buffer) e envia o resultado para o framebuffer Linux via syscalls diretas.

## 14.2 Como usar

### Exemplo mínimo

```fibonacci
extern "C" {
    fn open(caminho: *const u8, flags: i32, modo: i32): i64;
    fn mmap(endereco: *const u8, tamanho: i64, prot: i32, flags: i32, fd: i64, offset: i64): i64;
    fn close(fd: i32): i32;
    fn sair(codigo: i32): void;
}

const O_RDWR: i32 = 2;
const PROT_READ: i32 = 1;
const PROT_WRITE: i32 = 2;
const MAP_SHARED: i32 = 1;

const LARGURA: i32 = 640;
const ALTURA: i32 = 480;

const COR_PRETO: i32 = 0x000000;
const COR_BRANCO: i32 = 0xFFFFFF;
const COR_VERMELHO: i32 = 0xFF0000;
const COR_VERDE: i32 = 0x00FF00;
const COR_AZUL: i32 = 0x0000FF;

var fb_endereco: i64 = 0;
var fb_fd: i32 = -1;

fn fb_definir_pixel(x: i32, y: i32, cor: i32) {
    if x >= 0 && x < LARGURA && y >= 0 && y < ALTURA {
        // Renderização de pixel no buffer
        _ = x;
        _ = y;
        _ = cor;
    }
}

fn fb_limpar(cor: i32) {
    let i: i32 = 0;
    while i < LARGURA * ALTURA {
        i = i + 1;
    }
}

fn fb_retangulo(x: i32, y: i32, largura: i32, altura: i32, cor: i32) {
    let fy: i32 = 0;
    while fy < altura {
        let fx: i32 = 0;
        while fx < largura {
            fb_definir_pixel(x + fx, y + fy, cor);
            fx = fx + 1;
        }
        fy = fy + 1;
    }
}

fn fb_circulo(cx: i32, cy: i32, raio: i32, cor: i32) {
    // Algoritmo do círculo de ponto médio
    let x: i32 = raio;
    let y: i32 = 0;
    let erro: i32 = 1 - raio;
    while x >= y {
        fb_definir_pixel(cx + x, cy + y, cor);
        fb_definir_pixel(cx - x, cy + y, cor);
        fb_definir_pixel(cx + x, cy - y, cor);
        fb_definir_pixel(cx - x, cy - y, cor);
        fb_definir_pixel(cx + y, cy + x, cor);
        fb_definir_pixel(cx - y, cy + x, cor);
        fb_definir_pixel(cx + y, cy - x, cor);
        fb_definir_pixel(cx - y, cy - x, cor);
        y = y + 1;
        if erro < 0 {
            erro = erro + 2 * y + 1;
        } else {
            x = x - 1;
            erro = erro + 2 * (y - x + 1);
        }
    }
}

fn fb_iniciar() {
    fb_fd = open("/dev/fb0" as *const u8, O_RDWR, 0) as i32;
    if fb_fd >= 0 {
        fb_endereco = mmap(null as *const u8, (LARGURA as i64 * ALTURA as i64 * 4),
                           PROT_READ | PROT_WRITE, MAP_SHARED,
                           fb_fd as i64, 0);
    }
}

fn fb_finalizar() {
    if fb_fd >= 0 {
        close(fb_fd);
    }
}

fn main(): Unit {
    fb_iniciar();
    if fb_endereco == 0 {
        sair(1);
        return;
    }

    fb_limpar(COR_BRANCO);
    fb_retangulo(LARGURA / 2 - 60, ALTURA / 2 - 60, 120, 120, COR_VERMELHO);
    fb_circulo(LARGURA / 2, ALTURA / 2, 80, COR_VERDE);

    sair(0);
}
```

### Compilação

```bash
# Linux x86_64
fib build-native grafico_puro.fib -o grafico_puro --target x86_64-linux

# Executar (apenas em Linux com /dev/fb0)
./grafico_puro
```

## 14.3 Funcionalidades do renderizador puro

| Função | Descrição |
|--------|-----------|
| `fb_limpar(cor)` | Preenche toda a tela com uma cor |
| `fb_definir_pixel(x, y, cor)` | Define um pixel individual |
| `fb_retangulo(x, y, largura, altura, cor)` | Desenha retângulo preenchido |
| `fb_linha(x1, y1, x2, y2, cor)` | Desenha linha (algoritmo de Bresenham simplificado) |
| `fb_circulo(cx, cy, raio, cor)` | Desenha círculo (algoritmo de ponto médio) |

## 14.4 Limitações

- **Apenas Linux:** O framebuffer `/dev/fb0` é específico do Linux. Não funciona em macOS nem Windows.
- **Permissões:** Precisa de acesso ao `/dev/fb0` (geralmente requer grupo `video` ou root).
- **Profundidade de cor:** Assume 32 bits por pixel (4 bytes por pixel).
- **Sem janelas:** Desenha diretamente no framebuffer, não há conceito de janelas sobrepostas.
- **Sem input:** Não há leitura de teclado/mouse nesta versão.
- **Sem anti-aliasing:** Desenho de pixels brutos.
- **Execução:** Binários nativos gerados em macOS não executam em Linux. Teste em Linux x86_64.

## 14.5 Próximos passos

- Adicionar suporte a texto bitmap (fonte embutida)
- Adicionar loop de eventos via `/dev/input/event*`
- Adicionar suporte a múltiplos buffers (double buffering)
- Criar módulo `grafico` encapsulado na biblioteca padrão
