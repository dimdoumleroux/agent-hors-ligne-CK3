# Contribuer

Le projet est développé en Rust et utilise Ollama pour l’agent CK3.

## Flux de travail

1. Les changements sont préparés sur une branche de travail, jamais directement sur `main`.
2. Chaque modification reste ciblée et s’appuie sur le code et les conventions existants.
3. Avant de proposer un changement, exécuter les vérifications disponibles :

   ```powershell
   cargo fmt --check
   cargo test
   cargo clippy --all-targets --all-features -- -D warnings
   ```

4. Les résultats de ces commandes doivent être indiqués. Si elles n’ont pas pu être exécutées, le préciser.
5. Les artefacts compilés (`target/`) et les secrets ne doivent pas être commités.
6. Les changements validés sont proposés via une pull request vers `main` pour revue avant fusion.

## Demander une modification

Décrire le comportement attendu, les étapes pour le reproduire et, si possible, les messages d’erreur ou captures utiles. Les changements apportés au dépôt sont présentés avec un résumé et les vérifications réellement effectuées.
