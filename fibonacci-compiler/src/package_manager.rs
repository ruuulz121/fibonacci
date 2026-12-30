//! Gerenciador de pacotes básico da linguagem fibonacci.
//! Lê e grava o manifesto `lume.toml`, resolve dependências e mantém um
//! registry local de pacotes em ~/.fibonacci/packages.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Representa o manifesto `lume.toml` de um projeto.
#[derive(Debug, Clone)]
pub struct Manifesto {
    pub nome: String,
    pub versao: String,
    pub dependencias: HashMap<String, String>, // pacote -> versão
}

impl Manifesto {
    pub fn novo(nome: &str, versao: &str) -> Self {
        Self {
            nome: nome.to_string(),
            versao: versao.to_string(),
            dependencias: HashMap::new(),
        }
    }

    pub fn carregar(caminho: &Path) -> Result<Self, String> {
        let conteudo = fs::read_to_string(caminho).map_err(|e| e.to_string())?;
        Self::parse_manifesto(&conteudo)
    }

    pub fn salvar(&self, caminho: &Path) -> Result<(), String> {
        let mut texto = format!(
            "[package]\nnome = \"{}\"\nversao = \"{}\"\n\n[dependencias]\n",
            self.nome, self.versao
        );
        for (pacote, versao) in &self.dependencias {
            texto.push_str(&format!("{} = \"{}\"\n", pacote, versao));
        }
        fs::write(caminho, texto).map_err(|e| e.to_string())
    }

    fn parse_manifesto(conteudo: &str) -> Result<Self, String> {
        // Parser TOML simplificado, suficiente para o manifesto padrão.
        let mut nome = String::new();
        let mut versao = String::new();
        let mut dependencias = HashMap::new();
        let mut secao_dependencias = false;

        for linha in conteudo.lines() {
            let linha = linha.trim();
            if linha.is_empty() || linha.starts_with('#') {
                continue;
            }

            match linha {
                "[package]" => secao_dependencias = false,
                "[dependencias]" => secao_dependencias = true,
                _ => {
                    if secao_dependencias {
                        if let Some((pos)) = linha.find('=') {
                            let chave = linha[..pos].trim().trim_matches('"').to_string();
                            let valor = linha[pos + 1..].trim().trim_matches('"').to_string();
                            dependencias.insert(chave, valor);
                        }
                    } else if linha.starts_with("nome =") {
                        nome = extrair_valor_aspa(linha);
                    } else if linha.starts_with("versao =") {
                        versao = extrair_valor_aspa(linha);
                    }
                }
            }
        }

        Ok(Self { nome, versao, dependencias })
    }
}

fn extrair_valor_aspa(linha: &str) -> String {
    let inicio = linha.find('"').unwrap_or(0) + 1;
    let fim = linha[inicio..].find('"').unwrap_or(0);
    linha[inicio..inicio + fim].to_string()
}

/// Caminho do registry local de pacotes (~/.fibonacci/packages).
fn registry_dir() -> PathBuf {
    std::env::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".fibonacci")
        .join("packages")
}

/// Adiciona uma dependência ao manifesto `lume.toml` no diretório atual.
pub fn adicionar_dependencia(pacote: &str, versao: Option<&str>) -> Result<(), String> {
    let manifesto_path = Path::new("lume.toml");
    let mut manifesto = if manifesto_path.exists() {
        Manifesto::carregar(manifesto_path)?
    } else {
        Manifesto::novo("projeto", "0.1.0")
    };

    let versao = versao.unwrap_or("*");
    manifesto.dependencias.insert(pacote.to_string(), versao.to_string());
    manifesto.salvar(manifesto_path)?;

    println!("Adicionado {}@{} ao manifesto.", pacote, versao);
    Ok(())
}

/// Instala as dependências declaradas no manifesto.
pub fn instalar_dependencias(manifesto_path: Option<&str>) -> Result<(), String> {
    let caminho = manifesto_path.unwrap_or("lume.toml");
    let manifesto = Manifesto::carregar(Path::new(caminho))?;

    let registry = registry_dir();
    fs::create_dir_all(&registry).map_err(|e| e.to_string())?;

    for (pacote, versao) in &manifesto.dependencias {
        let destino = registry.join(pacote);
        if !destino.exists() {
            // Simulação de download: cria um marcador local
            fs::create_dir_all(&destino).map_err(|e| e.to_string())?;
            let marcador = format!("pacote {} versão {}", pacote, versao);
            fs::write(destino.join(".fibonacci-pkg"), marcador).map_err(|e| e.to_string())?;
        }
        println!("Instalado {}@{}", pacote, versao);
    }

    println!("Dependências instaladas com sucesso.");
    Ok(())
}

/// Lista os pacotes instalados no registry local.
pub fn listar_instalados() -> Result<Vec<String>, String> {
    let registry = registry_dir();
    if !registry.exists() {
        return Ok(Vec::new());
    }

    let mut pacotes = Vec::new();
    for entry in fs::read_dir(&registry).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            if let Some(nome) = entry.file_name().to_str() {
                pacotes.push(nome.to_string());
            }
        }
    }
    Ok(pacotes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_manifesto() {
        let conteudo = r#"[package]
nome = "meu_pacote"
versao = "1.0.0"

[dependencias]
io = "1.0"
json = "*"
"#;
        let manifesto = Manifesto::parse_manifesto(conteudo).unwrap();
        assert_eq!(manifesto.nome, "meu_pacote");
        assert_eq!(manifesto.versao, "1.0.0");
        assert_eq!(manifesto.dependencias.get("io"), Some(&"1.0".to_string()));
        assert_eq!(manifesto.dependencias.get("json"), Some(&"*".to_string()));
    }
}
