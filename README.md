# CK3 AI Agent (Rust + Ollama hors-ligne)

Agent IA codé en **Rust** utilisant **Ollama en local (100% hors-ligne)** pour :
1. **Discuter stratégie** avec toi sur ta partie solo *Crusader Kings III* (économie, guerres, succession, vassaux, alliances, stress, religion/culture) en se basant sur l'état **réel** de ta partie.
2. **Agir directement sur le jeu** : pause/vitesse, ouverture des panneaux, raccourcis clavier, clics normalisés, captures d'écran (vision Ollama optionnelle) et exécution de scripts Paradox via la console debug (`-debug_mode`).

## Architecture

- `src/main.rs` : CLI (`clap`) et boucle de conversation interactive avec commandes `/...`
- `src/ollama.rs` : Client HTTP local `/api/tags` + `/api/chat` (tool-calling natif + repli automatique par blocs ```` ```ck3-action ```` si le modèle ne gère pas les tools + support vision base64)
- `src/state/` :
  - `debug_log.rs` : Télémétrie en direct `[CK3_AI]` lue depuis `logs/debug.log`
  - `save_parser.rs` : Lecteur de sauvegardes `.ck3` (métadonnées, gamestate texte décompressé et archives ZIP intégrées)
  - `zip_reader.rs` : Extracteur ZIP minimaliste pur Rust (`flate2`) gérant le préfixe `SAV...` de CK3
- `src/win32.rs` : FFI Win32 pur (`SendInput` indépendant AZERTY/QWERTY via `KEYEVENTF_UNICODE`, capture GDI PNG)
- `src/actions.rs` : Actions CK3 validées + journal d'audit JSONL (`actions_audit.jsonl`)
- `src/tools.rs` : Outils exposés au modèle Ollama avec garde-fou de confirmation
- `src/advisor.rs` : Prompt système expert CK3 en français et boucle d'agents multi-étapes
- `ck3_mod/ck3_ai_bridge/` : Mod compagnon léger pour la télémétrie live

## Prérequis

1. **Rust** (`cargo`) — déjà installé si tu compiles ce projet.
2. **Ollama** lancé en local (`ollama serve`) avec au moins un modèle, par exemple :
   - Recommandé pour le tool-calling en français : `qwen2.5:14b` (ou `qwen2.5:7b` / `qwen3:8b` / `llama3.1:8b`)
   - Optionnel pour l'analyse de captures (`/scan`) : `qwen2.5vl:7b`, `llava:13b` ou `gemma3:12b`
3. **Crusader Kings III** (solo) avec l'option de lancement **`-debug_mode`** (dans Steam > Propriétés > Options de lancement, ou dans le launcher Paradox). Cela active :
   - la console debug pour exécuter `run ck3_ai_action.txt`,
   - les sauvegardes non compressées lisibles intégralement,
   - la télémétrie en direct du mod compagnon.

## Installation rapide

```powershell
cd C:\Users\fylip\.gemini\antigravity\scratch\ck3-ai-agent

# 1. Compiler en release
cargo build --release

# 2. Installer le mod compagnon dans Documents/Paradox Interactive/Crusader Kings III/mod/
.\target\release\ck3-ai-agent.exe --install-mod

# 3. Diagnostic complet (Ollama, dossier CK3, sauvegarde, fenêtre)
.\target\release\ck3-ai-agent.exe --check
```

Pense ensuite à activer **`CK3 AI Bridge`** dans ton playset du launcher Paradox.

## Utilisation

```powershell
# Lancer en mode confirmation (par défaut : te demande o/N avant chaque action sur CK3)
.\target\release\ck3-ai-agent.exe

# Choisir un modèle Ollama précis
.\target\release\ck3-ai-agent.exe --model qwen2.5:7b

# Mode pilote automatique (exécute les actions directement sans demander)
.\target\release\ck3-ai-agent.exe --mode auto

# Mode simulation pure (aucune touche envoyée à CK3)
.\target\release\ck3-ai-agent.exe --mode dry-run

# Clavier QWERTY si la console ne s'ouvre pas avec la touche AZERTY ²
.\target\release\ck3-ai-agent.exe --console-key qwerty
```

### Commandes dans le chat

| Commande | Action |
|---|---|
| `/etat` ou `/state` | Recharge et affiche l'état actuel (live + sauvegarde) |
| `/export` | Déclenche l'export live via le mod compagnon et relit `debug.log` |
| `/scan` | Capture la fenêtre CK3 et la fait analyser (modèle vision) |
| `/models` | Liste les modèles Ollama installés localement |
| `/model <nom>` | Change de modèle Ollama à chaud |
| `/mode <confirm\|auto\|dry-run>` | Change le mode d'exécution |
| `/console <azerty\|qwerty\|oem5\|f12>` | Configure la touche d'ouverture de la console debug |
| `/install-mod` | Installe le mod compagnon `ck3_ai_bridge` |
| `/audit` | Affiche les 10 dernières actions exécutées/simulées |
| `/reset` | Réinitialise la conversation en gardant l'état actuel |
| `/quit` | Quitte |

### Exemples de discussions

- *"Analyse ma situation actuelle : quelles sont mes 2 meilleures priorités pour sécuriser ma succession et m'agrandir ?"*
- *"Mets le jeu en pause et ouvre le panneau militaire."*
- *"Lance un export en direct puis propose-moi un plan sur 10 ans."*
- *"Exécute un script pour réduire mon stress de 25 et note-le dans le journal."*

## Notes importantes (solo uniquement)

- Les commandes via la console (`-debug_mode`) et le mod `ck3_ai_bridge` sont prévues uniquement pour tes parties **solo** (Ironman / succès désactivés).
- Toutes les actions mutantes passent par `actions_audit.jsonl` dans `.ck3_ai_data/`.
- Sur Windows, la touche `²` (AZERTY) et `` ` `` (QWERTY) partagent le scancode `0x29`. Le texte `run ck3_ai_action.txt` est saisi via `KEYEVENTF_UNICODE`, donc indépendant de la disposition du clavier.
