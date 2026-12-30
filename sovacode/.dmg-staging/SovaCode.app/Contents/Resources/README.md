# SovaCode

Agente de codificação de código aberto (fork do OpenCode).

## Características
- Nome: **SovaCode** (renomeado de OpenCode — todas as referências alteradas)
- Tema: **Azul escuro e preto** (`src/theme.ts`)
- Plugin necessário incluído: **OpenCode-Unlimited**  
  Fonte original: https://github.com/Tazmyan/OpenCode-Unlimited

## Estrutura
```
sovacode/
├── package.json
├── tsconfig.json
├── install.sh
├── bin/
│   ├── sovcode.js           # ponto de entrada do SovaCode
│   └── opencode-unlimited   # CLI original do OpenCode-Unlimited
└── src/
    ├── index.ts             # inicialização do SovaCode
    ├── theme.ts             # tema azul escuro e preto
    └── plugins/
        ├── index.ts
        ├── openCodeUnlimited.ts   # integração do plugin (TS)
        ├── unlimited-shield.js    # shield original (JS)
        └── lib/                   # bibliotecas originais (db-tools, egress, identity, log-watch, model-switch, oc-info, proxy-bridge, proxy-health, session-reid)
```

## Plugin OpenCode-Unlimited
O plugin original foi incluído completo em `src/plugins/` (arquivo `unlimited-shield.js` e a pasta `lib/` com todas as bibliotecas: `db-tools.js`, `egress.js`, `identity.js`, `log-watch.js`, `model-switch.js`, `oc-info.js`, `proxy-bridge.js`, `proxy-health.js`, `session-reid.js`).

Ele permite:
- Exibir o consumo real do limite diário de mensagens gratuitas
- Observar o log e rotacionar automaticamente quando o limite atinge
- Limpar o banner de limite armazenado
- Rotacionar o device id local
- Mover para uma nova saída de rede (IP/proxy)

## Instalação e uso
```bash
cd sovacode
npm install
npm run build
node bin/sovcode.js
```

O plugin OpenCode-Unlimited é carregado automaticamente na inicialização.

## Licença
MIT
