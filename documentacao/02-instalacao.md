# 2. Instalação

A distribuição da fibonacci consiste em um único binário chamado `fib`, que contém o compilador, a VM, o formatador e o gerenciador de pacotes.

## 2.1 Pré-requisitos

- Conexão com internet para baixar o binário.
- Permissão de administrador (opcional, para instalação em diretório do sistema).

## 2.2 Windows

### Baixando o instalador

1. Acesse a página de releases do projeto.
2. Baixe `fib-0.1.0-windows-x86_64.zip` (ou `fib-0.1.0-windows-aarch64.zip` para ARM).
3. Extraia o arquivo `fib.exe` para uma pasta de sua escolha, por exemplo `C:\fibonacci\bin`.

### Adicionando ao PATH

1. Abra o **Painel de Controle > Sistema > Configurações avançadas do sistema > Variáveis de Ambiente**.
2. Em **Variáveis do sistema**, selecione `Path` e clique em **Editar**.
3. Clique em **Novo** e cole o caminho da pasta, por exemplo: `C:\fibonacci\bin`.
4. Reinicie o terminal.

### Verificando

Abra o Prompt de Comando ou PowerShell e digite:

```powershell
fib --version
```

Você deve ver algo como:

```
fib 0.1.0
```

## 2.3 Linux

### Usando o pacote pré-compilado

```bash
# Baixar (exemplo para x86_64)
wget https://exemplo.com/releases/fib-0.1.0-linux-x86_64.tar.gz

# Extrair
tar -xzf fib-0.1.0-linux-x86_64.tar.gz

# Mover para /usr/local/bin (requer sudo)
sudo mv fib /usr/local/bin/
```

### Verificando

```bash
fib --version
```

Saída esperada:

```
fib 0.1.0
```

### Dependências de sistema

O binário `fib` é estaticamente vinculado sempre que possível. Em algumas distribuições, pode ser necessário instalar:

```bash
# Debian/Ubuntu
sudo apt-get install libssl-dev ca-certificates

# Fedora
sudo dnf install openssl ca-certificates

# Arch
sudo pacman -S openssl ca-certificates
```

## 2.4 macOS

### Usando o pacote pré-compilado

```bash
# Baixar (Intel)
curl -LO https://exemplo.com/releases/fib-0.1.0-macos-x86_64.tar.gz

# Ou Apple Silicon
curl -LO https://exemplo.com/releases/fib-0.1.0-macos-aarch64.tar.gz

# Extrair
tar -xzf fib-0.1.0-macos-*.tar.gz

# Mover para /usr/local/bin (requer sudo)
sudo mv fib /usr/local/bin/
```

### Verificando

```bash
fib --version
```

Saída esperada:

```
fib 0.1.0
```

### Nota sobre Gatekeeper

Se o macOS bloquear a execução do binário não assinado, execute:

```bash
xattr -d com.apple.quarantine /usr/local/bin/fib
```

## 2.5 Compilando a partir do código-fonte

Como o compilador é escrito em Rust, você precisará do [Rust toolchain](https://rustup.rs/).

```bash
# Clonar o repositório
git clone https://github.com/ruuulz121/fibonacci.git
cd fibonacci

# Compilar (o crate do compilador fica em fibonacci-compiler/)
cd fibonacci-compiler
cargo build --release

# O binário ficará em fibonacci-compiler/target/release/fib

### Alvos de compilação nativa

O comando `fib build-native` suporta três alvos (`-t`/`--target`):

| Alvo | Formato | Plataforma |
|------|---------|------------|
| `x86_64-linux` | ELF64 | Linux x86_64 (padrão) |
| `x86_64-macos` | Mach-O | macOS x86_64 |
| `x86_64-windows` | PE32+ | Windows x86_64 |

Exemplos:

```bash
fib build-native src/main.fib -o programa                          # Linux ELF64 (padrão)
fib build-native src/main.fib -o programa --target x86_64-macos    # macOS Mach-O
fib build-native src/main.fib -o programa.exe --target x86_64-windows  # Windows PE32+
```

Binários gerados em uma plataforma não são executáveis em outra (por exemplo,
um ELF Linux não roda em macOS nem Windows). Use `fib run` para executar em
qualquer plataforma com o Rust instalado.

## 2.6 Desinstalação

Basta remover o binário `fib` (ou `fib.exe`) e a pasta do registry local, se desejado:

- Windows: `C:\Users\<usuario>\.fibonacci\`
- Linux/macOS: `~/.fibonacci/`
