# Interface Web locale CK3

Une interface de navigateur locale est disponible en mode opt-in, sans remplacer le CLI.

## Démarrer

```sh
cargo run -- --web
```

Ouvrez **http://127.0.0.1:3030/** dans le navigateur. Le serveur écoute exclusivement sur l'adresse IPv4 loopback `127.0.0.1` et n'accepte que ce Host local. Choisissez un autre port avec `--web-port 3031` (plage portale valide: 0–65535; 0 demande un port éphémère affiché dans le terminal). L'interface ne tente pas d'ouvrir le navigateur automatiquement.

Les options usuelles restent disponibles, par exemple:

```sh
cargo run -- --web --mode dry-run --model qwen2.5:14b
cargo run -- --check
cargo run -- --oneshot "Comment sécuriser ma succession ?"
```

Sans `--web`, le comportement interactif CLI préexistant reste utilisé.

## Onglets et commandes

La page unique présente les statistiques exposées par la télémétrie live ou la sauvegarde CK3, événements récents, informations de royaume, conversation Ollama, actualisation périodique, pause/vitesse et raccourcis vers personnage, domaine, armée, conseil et intrigue.

Routes HTTP locales: `GET /`, `GET /api/state`, `GET /api/models`, `POST /api/chat`, `POST /api/action`. Les actions validées sont limitées à pause, vitesse et ouverture des panneaux pris en charge. Aucune route web n'offre l'exécution de scripts Paradox, l'envoi arbitraire de touches, ou les clics écran.

Les appels d'outils lancés par la conversation sont forcés en mode dry-run. Une action de jeu n'est exécutée qu'après clic explicite sur un bouton de commande. N'exposez pas le port via un proxy/tunnel; le contrôle loopback n'est pas une authentification utilisateur. La requête HTTP est limitée à 64 Ko; les messages à 8000 octets.
