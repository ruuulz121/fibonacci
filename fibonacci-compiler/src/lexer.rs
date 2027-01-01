//! Analisador léxico (scanner) da linguagem fibonacci.
//! Converte texto-fonte em uma lista de tokens, seguindo a especificação da Etapa 2.

use std::iter::Peekable;
use std::str::Chars;

/// Representa um token produzido pelo analisador léxico.
#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    // Identificadores e literais
    Identificador(String),
    NumeroInteiro(i64),
    NumeroFlutuante(f64),
    Caractere(char),
    String(String),

    // Palavras-chave
    Pacote,
    Importar,
    Como,
    De,
    Publico,
    Let,
    Mut,
    Const,
    Fn,
    Spawn,
    Async,
    Await,
    Estrutura,
    Enum,
    Tipo,
    Trait,
    Impl,
    Se,
    Senao,
    Para,
    Enquanto,
    Loop,
    Pausa,
    Continue,
    Retorne,
    Try,
    Handle,
    Match,
    Correspondente, // '_'
    Inseguro,
    Externo, // extern
    Verdadeiro,
    Falso,
    Nulo,
    In,
    Unidade, // não é palavra-chave, mas usamos para representar Unit no AST

    // Pontuação e operadores
    PontoEVirgula,
    DoisPontos,
    DuploDoisPontos, // '::' (acesso qualificado de módulo)
    Virgula,
    Ponto,
    AbreParentes,
    FechaParentes,
    AbreChave,
    FechaChave,
    AbreColchete,
    FechaColchete,
    SetaGorda,       // =>
    Atribuicao,      // =
    MaisAtribuicao,  // +=
    MenosAtribuicao, // -=
    VezesAtribuicao, // *=
    DivisaoAtribuicao, // /=
    ModuloAtribuicao, // %=
    Mais,
    Menos,
    Vezes,
    Divisao,
    Modulo,
    Igual,
    Diferente,
    Menor,
    Maior,
    MenorIgual,
    MaiorIgual,
    E,    // &&
    Ou,   // ||
    Nao,  // !
    Esperar,  // await
    EnviarOp, // send
    ReceberOp, // recv
    PontoInterrogacao, // ?

    FimDeArquivo,
}

/// Posição no código-fonte (linha e coluna) para mensagens de erro.
#[derive(Debug, Clone)]
pub struct Span {
    pub linha: usize,
    pub coluna: usize,
}

/// Um token com sua posição no código-fonte.
#[derive(Debug, Clone)]
pub struct TokenComSpan {
    pub token: Token,
    pub span: Span,
}

pub struct Lexer {
    entrada: Chars<'static>, // usamos 'static para simplificar; em produção usaríamos slices com lifetimes
    posicao_linha: usize,
    posicao_coluna: usize,
    caractere_atual: Option<char>,
}

impl Lexer {
    pub fn new(codigo: &str) -> Self {
        // Nota: unsafe usado apenas para evitar complexidade de lifetimes neste esqueleto.
        // Em uma versão final, trabalharíamos com &str e índices de byte.
        let entrada = unsafe { std::mem::transmute::<Chars<'_>, Chars<'static>>(codigo.chars()) };
        let mut lexer = Self {
            entrada,
            posicao_linha: 1,
            posicao_coluna: 1,
            caractere_atual: None,
        };
        lexer.caractere_atual = lexer.entrada.next();
        lexer
    }

    /// Converte todo o código-fonte em tokens.
    pub fn tokenizar(&mut self) -> Result<Vec<TokenComSpan>, String> {
        let mut tokens = Vec::new();

        loop {
            let token = self.proximo_token()?;
            let span = Span {
                linha: self.posicao_linha,
                coluna: self.posicao_coluna,
            };
            tokens.push(TokenComSpan { token: token.clone(), span });

            if matches!(tokens.last().unwrap().token, Token::FimDeArquivo) {
                break;
            }
        }

        Ok(tokens)
    }

    fn proximo_token(&mut self) -> Result<Token, String> {
        self.pular_espacos_e_comentarios();

        let c = match self.caractere_atual {
            Some(c) => c,
            None => return Ok(Token::FimDeArquivo),
        };

        match c {
            'a'..='z' | 'A'..='Z' | '_' => Ok(self.ler_identificador_ou_palavra_chave()),
            '0'..='9' => self.ler_numero(),
            '"' => Ok(Token::String(self.ler_string()?)),
            '\'' => Ok(Token::Caractere(self.ler_caractere()?)),

            ';' => { self.avancar(); Ok(Token::PontoEVirgula) }
            ':' => {
                self.avancar();
                if self.caractere_atual == Some(':') {
                    self.avancar();
                    Ok(Token::DuploDoisPontos)
                } else {
                    Ok(Token::DoisPontos)
                }
            }
            ',' => { self.avancar(); Ok(Token::Virgula) }
            '.' => { self.avancar(); Ok(Token::Ponto) }
            '(' => { self.avancar(); Ok(Token::AbreParentes) }
            ')' => { self.avancar(); Ok(Token::FechaParentes) }
            '{' => { self.avancar(); Ok(Token::AbreChave) }
            '}' => { self.avancar(); Ok(Token::FechaChave) }
            '[' => { self.avancar(); Ok(Token::AbreColchete) }
            ']' => { self.avancar(); Ok(Token::FechaColchete) }

            '=' => {
                self.avancar();
                if self.caractere_atual == Some('=') {
                    self.avancar();
                    Ok(Token::Igual)
                } else if self.caractere_atual == Some('>') {
                    self.avancar();
                    Ok(Token::SetaGorda)
                } else {
                    Ok(Token::Atribuicao)
                }
            }
            '!' => {
                self.avancar();
                if self.caractere_atual == Some('=') {
                    self.avancar();
                    Ok(Token::Diferente)
                } else {
                    Ok(Token::Nao)
                }
            }
            '<' => {
                self.avancar();
                if self.caractere_atual == Some('=') {
                    self.avancar();
                    Ok(Token::MenorIgual)
                } else {
                    Ok(Token::Menor)
                }
            }
            '>' => {
                self.avancar();
                if self.caractere_atual == Some('=') {
                    self.avancar();
                    Ok(Token::MaiorIgual)
                } else {
                    Ok(Token::Maior)
                }
            }
            '+' => {
                self.avancar();
                if self.caractere_atual == Some('=') {
                    self.avancar();
                    Ok(Token::MaisAtribuicao)
                } else {
                    Ok(Token::Mais)
                }
            }
            '-' => {
                self.avancar();
                if self.caractere_atual == Some('=') {
                    self.avancar();
                    Ok(Token::MenosAtribuicao)
                } else {
                    Ok(Token::Menos)
                }
            }
            '*' => {
                self.avancar();
                if self.caractere_atual == Some('=') {
                    self.avancar();
                    Ok(Token::VezesAtribuicao)
                } else {
                    Ok(Token::Vezes)
                }
            }
            '/' => {
                self.avancar();
                if self.caractere_atual == Some('=') {
                    self.avancar();
                    Ok(Token::DivisaoAtribuicao)
                } else {
                    Ok(Token::Divisao)
                }
            }
            '%' => {
                self.avancar();
                if self.caractere_atual == Some('=') {
                    self.avancar();
                    Ok(Token::ModuloAtribuicao)
                } else {
                    Ok(Token::Modulo)
                }
            }
            '&' => {
                self.avancar();
                if self.caractere_atual == Some('&') {
                    self.avancar();
                    Ok(Token::E)
                } else {
                    Err("Caractere '&' inesperado. Esperado '&&'.".to_string())
                }
            }
            '|' => {
                self.avancar();
                if self.caractere_atual == Some('|') {
                    self.avancar();
                    Ok(Token::Ou)
                } else {
                    Err("Caractere '|' inesperado. Esperado '||'.".to_string())
                }
            }
            '?' => {
                self.avancar();
                Ok(Token::PontoInterrogacao)
            }
            _ => Err(format!("Caractere inesperado: '{}'", c)),
        }
    }

    fn pular_espacos_e_comentarios(&mut self) {
        loop {
            match self.caractere_atual {
                Some(' ') | Some('\t') | Some('\r') => {
                    self.avancar();
                }
                Some('\n') => {
                    self.posicao_linha += 1;
                    self.posicao_coluna = 1;
                    self.avancar();
                }
                Some('/') if self.proximo_caractere() == Some('/') => {
                    // Comentário de linha //
                    while let Some(c) = self.caractere_atual {
                        if c == '\n' { break; }
                        self.avancar();
                    }
                }
                Some('/') if self.proximo_caractere() == Some('*') => {
                    // Comentário de bloco /* ... */
                    self.avancar(); // consome '/'
                    self.avancar(); // consome '*'
                    while let Some(c) = self.caractere_atual {
                        if c == '*' && self.proximo_caractere() == Some('/') {
                            self.avancar(); // consome '*'
                            self.avancar(); // consome '/'
                            break;
                        }
                        if c == '\n' {
                            self.posicao_linha += 1;
                            self.posicao_coluna = 1;
                        }
                        self.avancar();
                    }
                }
                _ => break,
            }
        }
    }

    fn ler_identificador_ou_palavra_chave(&mut self) -> Token {
        let mut s = String::new();
        while let Some(c) = self.caractere_atual {
            if c.is_alphanumeric() || c == '_' {
                s.push(c);
                self.avancar();
            } else {
                break;
            }
        }

        match s.as_str() {
            "package" => Token::Pacote,
            "import" => Token::Importar,
            "as" => Token::Como,
            "from" => Token::De,
            "pub" => Token::Publico,
            "let" => Token::Let,
            "mut" => Token::Mut,
            "const" => Token::Const,
            "fn" => Token::Fn,
            "spawn" => Token::Spawn,
            "async" => Token::Async,
            "await" => Token::Esperar,
            "struct" => Token::Estrutura,
            "enum" => Token::Enum,
            "type" => Token::Tipo,
            "trait" => Token::Trait,
            "impl" => Token::Impl,
            "if" => Token::Se,
            "else" => Token::Senao,
            "for" => Token::Para,
            "while" => Token::Enquanto,
            "loop" => Token::Loop,
            "break" => Token::Pausa,
            "continue" => Token::Continue,
            "return" => Token::Retorne,
            "try" => Token::Try,
            "handle" => Token::Handle,
            "match" => Token::Match,
            "_" => Token::Correspondente,
            "unsafe" => Token::Inseguro,
            "extern" => Token::Externo,
            "true" => Token::Verdadeiro,
            "false" => Token::Falso,
            "null" => Token::Nulo,
            "in" => Token::In,
            _ => Token::Identificador(s),
        }
    }

    fn ler_numero(&mut self) -> Result<Token, String> {
        let mut s = String::new();
        let mut ponto_visto = false;

        while let Some(c) = self.caractere_atual {
            if c.is_ascii_digit() {
                s.push(c);
                self.avancar();
            } else if c == '.' && !ponto_visto {
                ponto_visto = true;
                s.push(c);
                self.avancar();
            } else {
                break;
            }
        }

        if ponto_visto {
            s.parse::<f64>()
                .map(Token::NumeroFlutuante)
                .map_err(|_| format!("Número de ponto flutuante inválido: '{}'", s))
        } else {
            s.parse::<i64>()
                .map(Token::NumeroInteiro)
                .map_err(|_| format!("Número inteiro inválido: '{}'", s))
        }
    }

    fn ler_string(&mut self) -> Result<String, String> {
        self.avancar(); // consome aspas de abertura
        let mut s = String::new();
        while let Some(c) = self.caractere_atual {
            if c == '"' {
                self.avancar(); // consome aspas de fechamento
                return Ok(s);
            } else if c == '\\' {
                self.avancar();
                let escape = match self.caractere_atual {
                    Some('n') => { self.avancar(); '\n' }
                    Some('t') => { self.avancar(); '\t' }
                    Some('\\') => { self.avancar(); '\\' }
                    Some('"') => { self.avancar(); '"' }
                    Some('\'') => { self.avancar(); '\'' }
                    Some(c) => return Err(format!("Sequência de escape inválida: '\\{}'", c)),
                    None => return Err("String não terminada".to_string()),
                };
                s.push(escape);
            } else if c == '\n' {
                return Err("String não terminada: quebra de linha não permitida".to_string());
            } else {
                s.push(c);
                self.avancar();
            }
        }
        Err("String não terminada".to_string())
    }

    fn ler_caractere(&mut self) -> Result<char, String> {
        self.avancar(); // consome aspas simples de abertura
        let c = match self.caractere_atual {
            Some('\\') => {
                self.avancar();
                match self.caractere_atual {
                    Some('n') => { self.avancar(); '\n' }
                    Some('t') => { self.avancar(); '\t' }
                    Some('\\') => { self.avancar(); '\\' }
                    Some('\'') => { self.avancar(); '\'' }
                    Some('"') => { self.avancar(); '"' }
                    Some(c) => return Err(format!("Escape inválido em caractere: '\\{}'", c)),
                    None => return Err("Caractere não terminado".to_string()),
                }
            }
            Some(c) => {
                self.avancar();
                c
            }
            None => return Err("Caractere vazio".to_string()),
        };

        // espera aspas de fechamento
        if self.caractere_atual != Some('\'') {
            return Err("Caractere não terminado: espere por '".to_string());
        }
        self.avancar();
        Ok(c)
    }

    fn proximo_caractere(&self) -> Option<char> {
        // Clonar o iterator é caro, mas suficiente para um esqueleto
        self.entrada.clone().next()
    }

    fn avancar(&mut self) {
        if let Some(c) = self.caractere_atual {
            if c == '\n' {
                self.posicao_linha += 1;
                self.posicao_coluna = 1;
            } else {
                self.posicao_coluna += 1;
            }
        }
        self.caractere_atual = self.entrada.next();
    }
}

// Corrigindo a chamada `self.avancar;` que era sintaticamente inválida no método ler_string.
// O método acima já está correto; esta linha foi deixada como lembrete durante a escrita.
// Em Rust, `self.avancar;` sem parênteses é apenas um acesso a método, não uma chamada.
// O corpo de `ler_string` já chama `self.avancar();` corretamente após a declaração da variável `s`.
