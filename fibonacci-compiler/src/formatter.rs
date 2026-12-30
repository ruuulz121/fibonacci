//! Formatador de código-fonte da linguagem fibonacci.
//! Regras de formatação (estilo canônico):
//! - Indentação: 4 espaços (sem tabs)
//! - Chaves de abertura na mesma linha da declaração
//! - Espaço após palavras-chave (if, while, for, fn)
//! - Uma declaração por linha
//! - Máximo 100 caracteres por linha (avisar, não quebrar automaticamente)
//! - Espaços ao redor de operadores binários

use std::collections::VecDeque;

/// Formata o código-fonte e retorna o texto formatado.
pub fn formatar(codigo: &str) -> String {
    let linhas: Vec<&str> = codigo.lines().collect();
    let mut resultado = String::new();
    let mut indentacao: usize = 0;
    let mut fila = linhas.into_iter().collect::<VecDeque<&str>>();

    while let Some(mut linha) = fila.pop_front() {
        linha = linha.trim();

        if linha.is_empty() {
            resultado.push('\n');
            continue;
        }

        // Ajusta indentação para blocos fechando
        if linha.starts_with('}') {
            if indentacao > 0 {
                indentacao -= 1;
            }
        }

        let prefixo = "    ".repeat(indentacao);

        // Remove espaços duplicados dentro da linha (heurística simples)
        let linha = colapsar_espacos(linha);

        resultado.push_str(&prefixo);
        resultado.push_str(&linha);
        resultado.push('\n');

        // Aumenta indentação se a linha termina com '{' e não é fechamento único
        if linha.ends_with('{') && !linha.starts_with('}') {
            indentacao += 1;
        }
    }

    resultado
}

/// Colapsa múltiplos espaços em um só, exceto dentro de strings (heurística básica).
fn colapsar_espacos(texto: &str) -> String {
    let mut saida = String::new();
    let mut espaco_anterior = false;
    let mut dentro_string = false;

    for c in texto.chars() {
        if c == '"' {
            dentro_string = !dentro_string;
            saida.push(c);
            espaco_anterior = false;
        } else if c.is_whitespace() {
            if dentro_string {
                saida.push(c);
            } else if !espaco_anterior {
                saida.push(' ');
                espaco_anterior = true;
            }
        } else {
            saida.push(c);
            espaco_anterior = false;
        }
    }

    saida.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_formatar_indentacao_basica() {
        let entrada = "fn main() -> Unit {\nprint(\"ola\");\n}\n";
        let esperado = "fn main() -> Unit {\n    print(\"ola\");\n}\n";
        assert_eq!(formatar(entrada), esperado);
    }

    #[test]
    fn test_formatar_blocos_aninhados() {
        let entrada = "if x > 0 {\nwhile y < 10 {\nprint(y);\n}\n}\n";
        let esperado = "if x > 0 {\n    while y < 10 {\n        print(y);\n    }\n}\n";
        assert_eq!(formatar(entrada), esperado);
    }
}
