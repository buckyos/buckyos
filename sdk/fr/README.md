<!-- source: sdk/zh_CN/README.md blob: 48096b63a6d8807d8b25f2789b6a80b834b8dbb2 -->
# Documentation développeur de BuckyOS

[English](../README.md) | [简体中文](../zh_CN/README.md) | **Français**

La documentation destinée aux développeurs tiers : comment mettre en place un environnement de développement, et comment développer et publier des applications sur BuckyOS. Les articles correspondent à l’implémentation actuelle ; ce qui n’est pas encore implémenté figure dans des paragraphes marqués « Prévu ».

Pour la conception de BuckyOS lui-même, voir la [documentation d’architecture](../../doc/fr/README.md).

## Hello BuckyOS

| Article | Contenu |
| --- | --- |
| [BuckyOS en bref](buckyos-in-brief.md) | Pour un développeur, ce qui distingue BuckyOS d’un « déploiement dans le cloud » |
| [Mettre en place l’environnement de développement](dev-environment.md) | Disposer d’une Zone où installer des applications, de la CLI et du SDK ; construire BuckyOS depuis les sources |
| [BuckyOS Runtime](runtime.md) | Comment une application obtient son identité, se connecte, puis trouve et appelle les services système |
| [Développer de préférence en TypeScript](typescript-first.md) | Pourquoi TypeScript est recommandé et comment commencer |

## Types d’application

| Article | Contenu |
| --- | --- |
| [Types d’applications : lequel développer](app-types.md) | Les six types d’application comparés, et comment choisir |
| [Extensions AiWorkspace](app-aiws-extension.md) | Écrire des contrôles pour AiWorkspace |
| [Applications web statiques](app-static-web.md) | Des applications réduites à un front-end |
| [Applications de script](app-script-host.md) | Des applications exécutées par l’hôte de scripts du système |
| [Porter une application existante](app-port-existing.md) | Empaqueter un programme serveur existant comme application BuckyOS |
| [Extensions de groupe auto-hébergé](app-self-host-group.md) | Écrire des extensions pour les groupes auto-hébergés |
| [Compétences](app-skills.md) | Écrire, empaqueter et installer des compétences pour les Agents |

## Capacités du système pour les applications

| Article | Contenu |
| --- | --- |
| [Intégrer une conversation avec un Agent dans votre application](app-conversation-embed.md) | Intégrer la vue de conversation du système dans votre propre page |
| [Envoyer des notifications à l’utilisateur](app-notify.md) | Comment une application envoie des notifications aux utilisateurs, et où ils les voient |

## Édition Entreprise et exploitation

| Article | Contenu |
| --- | --- |
| [BuckyOS Enterprise](enterprise/README.md) | Ce qu’est l’édition Entreprise et ce qui la distingue des autres éditions |
| [Guide de déploiement en entreprise](enterprise/deploy.md) | Installer, activer, ajouter des nœuds, mettre à jour |
| [API DNS : obtenir un jeton chez chaque fournisseur](enterprise/dns-providers/README.md) | Comment obtenir un jeton auprès de chaque fournisseur DNS pour une activation par API DNS |
| [Certificats personnels](enterprise/custom-cert.md) | Utiliser un certificat que vous avez acheté |
| [Chemins et ports](enterprise/paths-and-ports.md) | Les répertoires d’exécution et les ports des services |
| [Données essentielles, sauvegarde et restauration](enterprise/backup-and-key-data.md) | Quelles données sauvegarder et comment les restaurer |

## Référence

- Pour l’instant, les manuels de référence des modules du SDK se trouvent dans le dépôt buckyos-websdk : [doc/modules](https://github.com/buckyos/buckyos-websdk/tree/main/doc/modules).
- [Glossaire](../../doc/fr/glossary.md)
