# 11. Receitas

Soluções prontas para tarefas comuns em fibonacci.

## 11.1 Ler um arquivo de texto

```fibonacci
import fs;
import io;

fn main(): Unit {
    try {
        let conteudo = fs::ler_arquivo("dados.txt")?;
        io::print(conteudo);
    } handle Err(e) => {
        io::print("Erro ao ler arquivo: ");
        io::print(e);
        io::print("\n");
    }
}
```

## 11.2 Escrever um arquivo de texto

```fibonacci
import fs;

fn main(): Unit {
    try {
        fs::escrever_arquivo("saida.txt", "Olá, arquivo!\n")?;
    } handle Err(e) => {
        io::print("Erro ao escrever: ");
        io::print(e);
        io::print("\n");
    }
}
```

## 11.3 Fazer requisição HTTP GET

```fibonacci
import net;
import io;

fn main(): Unit {
    try {
        let resposta = net::get("https://api.exemplo.com/dados")?;
        io::print(resposta);
    } handle Err(e) => {
        io::print("Erro de rede: ");
        io::print(e);
    }
}
```

## 11.4 Trabalhar com JSON

```fibonacci
import json;
import io;

fn main(): Unit {
    let objeto = { nome: "Ana", idade: 30 };
    let texto = json::stringificar(objeto);
    io::print(texto);
    io::print("\n");

    try {
        let analisado = json::analisar('{"nome": "João", "idade": 25}')?;
        io::print(analisado.nome);
    } handle Err(e) => {
        io::print("JSON inválido: ");
        io::print(e);
    }
}
```

## 11.5 Usar filas de trabalho com canais

```fibonacci
package exemplo;

async fn produtor(canal: Chan<i32>): Unit {
    let mut i: i32 = 0;
    while i < 10 {
        send(canal, i);
        i = i + 1;
    }
}

async fn consumidor(canal: Chan<i32>): Unit {
    let mut recebidos: i32 = 0;
    while recebidos < 10 {
        let valor = recv(canal);
        print(valor);
        print("\n");
        recebidos = recebidos + 1;
    }
}

fn main(): Unit {
    let canal = Chan<i32>::new();

    async { produtor(canal); };
    async { consumidor(canal); };
}
```

## 11.6 Retry simples com loop

```fibonacci
fn buscar_com_retry(tentativas: i32): Result<string, string> {
    let mut tentativa: i32 = 0;
    while tentativa < tentativas {
        tentativa = tentativa + 1;
        let resultado = buscar_item(tentativa);
        match resultado {
            Result::Ok(valor) => return Result::Ok(valor),
            Result::Err(_) => { /* tenta novamente */ }
        }
    }
    return Result::Err("falhou após " + tentativa + " tentativas");
}
```

> **Nota:** A concatenação de `i32` com `string` requer conversão explícita (`inteiro_para_string`) na implementação atual.

## 11.7 Medir tempo de execução

```fibonacci
import time;
import io;

fn main(): Unit {
    let inicio = time::agora();
    // código a ser medido
    let fim = time::agora();
    let duracao = fim - inicio;
    io::print("Duração: ");
    io::print(duracao);
    io::print(" ms\n");
}
```

## 11.8 Estrutura de projeto padrão (template)

```
meu_projeto/
├── lume.toml
├── README.md
├── src/
│   ├── main.fib
│   ├── dominio.fib
│   ├── servico.fib
│   └── repositorio.fib
└── testes/
    ├── teste_dominio.fib
    └── teste_servico.fib
```
