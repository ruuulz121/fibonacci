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

Receita **verificada em v0.8.0** (testes `canal_simples_enva_e_recebe` e
`produtor_consumidor_com_corrotina`; exemplo executável em
`fibonacci-compiler/exemplos/produtor_consumidor.fib`).

Padrão real suportado: `canal_novo()` cria o canal; `async fn` cria a corrotina
produtora; `main` consome com `recv` (suspende até haver envio) e finaliza com
`await` na corrotina:

```fibonacci
package exemplo;

async fn produtor(canal: Chan<i32>): Unit {
    send(canal, 1);
    send(canal, 2);
    send(canal, 3);
    send(canal, 4);
    send(canal, 5);
}

fn main(): Unit {
    let canal = canal_novo();
    let p = produtor(canal);   // corrotina produtora (Futuro)

    // Cada recv suspende main até o produtor enviar.
    let v1 = recv(canal);
    let v2 = recv(canal);
    let v3 = recv(canal);
    let v4 = recv(canal);
    let v5 = recv(canal);

    print(v1); print(v2); print(v3); print(v4); print(v5);
    print("\n");

    let fim = await p;         // espera o produtor terminar
    print("produtor concluído\n");
}
```

Observações (limitações v0.8.0, documentadas em `13-status-funcionalidades.md`):
- Canais são sempre síncronos (`canal_novo()` sem argumento de buffer).
- `recv` é tipado como `Unit` pelo verificador (valor dinâmico em runtime);
  aritmética direta sobre o recebido exige conversão futura.
- O padrão antigo com `Chan<T>::new()` e blocos `async {}` **não existe** no
  compilador — foi removido desta documentação.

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
