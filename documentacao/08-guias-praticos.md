# 8. Guias práticos

## 8.1 Aplicativo de linha de comando: conversor de temperatura

Este aplicativo recebe uma temperatura em Celsius e imprime em Fahrenheit.

Arquivo `src/conversor.fib`:

```fibonacci
package conversor;

pub fn celsius_para_fahrenheit(c: f64): f64 {
    return c * 9.0 / 5.0 + 32.0;
}
```

Arquivo `src/main.fib`:

```fibonacci
package conversor;

import conversor;
import io;

fn main(): Unit {
    print("Digite a temperatura em Celsius: ");
    let entrada = io::ler_linha();
    let celsius = string_para_inteiro(entrada)?;  // simplificado para exemplo
    let fahrenheit = conversor::celsius_para_fahrenheit(celsius);
    print("Resultado: ");
    print(fahrenheit);
    print(" °F\n");
}
```

Execução:

```bash
fib run src/main.fib
```

> **Nota:** A função `string_para_inteiro` está no módulo `io` ou `string` da biblioteca padrão (conforme implementação da versão).

## 8.2 Serviço web simples

Este exemplo mostra como criar um serviço HTTP básico usando o módulo `net`.

Arquivo `src/servidor.fib`:

```fibonacci
package servico;

pub fn iniciar(porta: i32): Unit {
    // Implementação simplificada; o módulo net completo será estabilizado na v1.0
    print("Servidor iniciado na porta ");
    print(porta);
    print("\n");
}
```

Arquivo `src/main.fib`:

```fibonacci
package servico;

import servico;
import net;

fn main(): Unit {
    servico::iniciar(8080);

    try {
        let resposta = net::get("http://localhost:8080/status")?;
        print("Resposta: ");
        print(resposta);
        print("\n");
    } handle Err(e) => {
        print("Erro ao consultar serviço: ");
        print(e);
        print("\n");
    }
}
```

Execução:

```bash
fib run src/main.fib
```

## 8.3 Projeto grande com vários módulos

Estrutura recomendada para projetos grandes:

```
sistema_pagamentos/
├── lume.toml
├── src/
│   ├── main.fib
│   ├── modelo.fib
│   ├── processamento.fib
│   ├── validacao.fib
│   ├── persistencia.fib
│   └── api.fib
└── testes/
    ├── teste_modelo.fib
    └── teste_processamento.fib
```

### `lume.toml`

```toml
[package]
nome = "sistema_pagamentos"
versao = "1.0.0"

[dependencias]
io = "1.0"
json = "1.0"
fs = "1.0"
```

### `src/modelo.fib` — tipos de domínio

```fibonacci
package sistema_pagamentos;

pub struct Transacao {
    pub id: i64,
    pub valor: i64,        // em centavos
    pub status: string,    // "pendente", "aprovado", "recusado"
    pub data: i64,         // timestamp
}

pub enum StatusTransacao {
    Pendente,
    Aprovado,
    Recusado,
}
```

### `src/validacao.fib` — regras de negócio

```fibonacci
package sistema_pagamentos;

pub fn validar_transacao(t: Transacao): Result<Unit, string> {
    if t.valor <= 0 {
        return Result::Err("valor deve ser positivo");
    }
    if t.id <= 0 {
        return Result::Err("id inválido");
    }
    return Result::Ok(Unit);
}
```

### `src/processamento.fib` — lógica principal

```fibonacci
package sistema_pagamentos;

import validacao;

pub fn processar(t: Transacao): Result<Transacao, string> {
    try {
        validacao::validar_transacao(t)?;
        // simula processamento
        return Result::Ok(Transacao {
            id: t.id,
            valor: t.valor,
            status: "aprovado",
            data: t.data,
        });
    } handle Err(e) => {
        return Result::Err("processamento falhou: " + e);
    }
}
```

### `src/main.fib` — ponto de entrada

```fibonacci
package sistema_pagamentos;

import processamento;
import persistencia;
import io;

fn main(): Unit {
    let transacao = Transacao {
        id: 1001,
        valor: 15000,
        status: "pendente",
        data: time::agora(),
    };

    match processamento::processar(transacao) {
        Result::Ok(t) => {
            print("Transação aprovada: ");
            print(t.id);
            print("\n");
        }
        Result::Err(e) => {
            print("Transação recusada: ");
            print(e);
            print("\n");
        }
    }
}
```

### Testes

Arquivo `testes/teste_processamento.fib`:

```fibonacci
package sistema_pagamentos.teste;

import test;
import processamento;

fn test_transacao_valida(): Unit {
    let t = Transacao { id: 1, valor: 100, status: "pendente", data: 0 };
    let resultado = processamento::processar(t);
    match resultado {
        Result::Ok(processada) => {
            test::assert_igual(processada.status, "aprovado");
        }
        Result::Err(e) => {
            test::assert_igual(e, "inesperado");
        }
    }
}

fn main(): Unit {
    test_transacao_valida();
    print("Todos os testes do sistema de pagamentos passaram.\n");
}
```

Execução:

```bash
fib test
```
