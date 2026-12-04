<!-- source: sdk/zh_CN/enterprise/README.md blob: ca2951b659768162cc2ce734c0c5cfffbe555a59 -->
# BuckyOS Enterprise

Ce répertoire s’adresse aux intégrateurs système et aux administrateurs qui déploient et exploitent BuckyOS sur des serveurs. Cette page explique ce qu’est BuckyOS Enterprise, en quoi il diffère des deux autres éditions de BuckyOS, ce qui peut être déployé aujourd’hui, et de quoi traite chaque article de ce répertoire.

## Trois éditions

D’abord deux termes. Une Zone est un cloud logique appartenant à un utilisateur. Elle est formée d’un groupe d’appareils appartenant au même propriétaire, et c’est le périmètre de base que BuckyOS gère et ordonnance. Un OOD (Owner Online Device) est un nœud qui héberge les services centraux comme system-config (le stockage de configuration de la Zone) et l’ordonnanceur.

BuckyOS existe en trois éditions. Leur code de noyau est le même. Elles diffèrent par leur mode de livraison et leur usage :

| Édition | Livrée par | Tourne sur | Utilisateurs typiques |
| --- | --- | --- | --- |
| BuckyOS Desktop | Une application de bureau que l’utilisateur installe lui-même | Mac, Windows | Particuliers |
| BuckyOS (édition standard) | Préinstallée en usine par le fabricant du matériel | Les appareils complets choisis par le fabricant | Particuliers, familles, peu d’utilisateurs |
| BuckyOS Enterprise | Déployée pour une organisation par un intégrateur système | Les serveurs existants du client, ou des serveurs nouvellement achetés | Entreprises, équipes, institutions ; plusieurs utilisateurs dans une Zone |

« BuckyOS » sans suffixe désigne l’édition standard.

L’édition standard et BuckyOS Enterprise ont le même noyau. La différence tient à la chaîne de livraison : l’édition standard est préinstallée par le fabricant et l’utilisateur assure lui-même l’exploitation courante ; pour BuckyOS Enterprise, l’intégrateur choisit le matériel et le déploie sur place, et le client est encouragé à prévoir une personne chargée à temps partiel de la maintenance du système. La gestion des utilisateurs et des autorisations existe dans les deux éditions. Si BuckyOS Enterprise met l’accent sur le multi-utilisateur, c’est en raison de son usage, pas d’une différence de capacité technique.

### Nœud unique et cluster

BuckyOS Desktop est toujours une Zone à un seul nœud, et il n’est pas prévu de permettre à plusieurs installations de Desktop de former un cluster. La gestion d’un cluster touche presque toutes les couches du noyau : ordonnanceur, stockage, passerelle, haute disponibilité des services. La réaliser correctement demande du matériel et des contraintes d’exploitation dédiés. Or BuckyOS Desktop tourne sur un ordinateur personnel : quand l’ordinateur est éteint, la Zone est hors ligne, et des répliques supplémentaires n’y changeraient rien.

L’édition standard et BuckyOS Enterprise ne peuvent elles aussi être, pour l’instant, que des Zones à un seul OOD.

> **Prévu (partiellement implémenté) :** L’objectif pour l’édition standard et BuckyOS Enterprise est le cluster : une Zone a 1 ou 2n+1 OOD, 7 au maximum ; BuckyOS Enterprise démarre par défaut avec 3 OOD, pour la haute disponibilité. Ce qui existe déjà : le document de Zone peut lister plusieurs OOD ; avec plusieurs OOD, les OOD se découvrent sur le réseau local, établissent entre eux des tunnels rtcp, et le premier OOD se charge de l’initialisation. Ce qui n’est pas encore implémenté : sur chaque OOD, system-config est un stockage indépendant sur une seule machine, et les OOD ne répliquent pas les données entre eux ; une Zone à plusieurs OOD ne peut donc pas encore fonctionner complètement ; il n’existe pas de procédure pour ajouter un nœud à une Zone existante ; la sauvegarde et la restauration ne prennent en charge que les Zones à un seul OOD. Voir [Flux du noyau : amorçage](../../../doc/fr/flow-boot.md).

## Ce qui peut être déployé aujourd’hui

Aujourd’hui, vous pouvez installer BuckyOS sur un serveur Linux (x86_64 ou ARM64) et obtenir, après activation, une Zone à un seul OOD. Le noyau est le même que celui du futur BuckyOS Enterprise, et les sujets d’exploitation s’appliquent déjà : déploiement, domaine et certificats, chemins et ports, sauvegarde et restauration. Les articles de ce répertoire décrivent ce type de déploiement.

> **Prévu :** BuckyOS Enterprise en tant que produit est encore prévu, y compris le déploiement en cluster démarrant par défaut avec 3 OOD et les capacités de cluster énumérées ci-dessus.

## Articles de ce répertoire

- [Guide de déploiement en entreprise](deploy.md) : configuration requise du serveur, compilation et installation, activation, mise à niveau, désinstallation, et où regarder en cas de problème.
- [Configuration des fournisseurs DNS](dns-providers/README.md) : quand vous utilisez votre propre domaine et choisissez « API DNS », comment obtenir un jeton chez chaque fournisseur DNS et où le saisir.
- [Certificats personnels](custom-cert.md) : quand il faut envoyer votre propre certificat, quels noms le certificat doit couvrir, comment l’envoyer et le remplacer.
- [Chemins et ports](paths-and-ports.md) : ce que contient chaque sous-répertoire du répertoire d’exécution, et quels ports doivent être ouverts vers l’extérieur.
- [Données essentielles, sauvegarde et restauration](backup-and-key-data.md) : quelles données sont essentielles, comment les sauvegarder, et comment les restaurer sur la même machine ou sur une autre.

Pour découvrir d’abord BuckyOS lui-même, lisez la [Présentation de BuckyOS](../../../doc/fr/overview.md) et [BuckyOS en bref](../buckyos-in-brief.md).

## Implémentation

- `src/kernel/node_daemon/src/active_server.rs` : le service d’activation ; une Zone activée n’a qu’un seul OOD (`ood1`)
- `src/kernel/node_daemon/src/finder.rs`, `src/kernel/node_daemon/src/node_daemon.rs` : découverte sur le réseau local et rôles des OOD quand il y en a plusieurs
- `src/kernel/sys_config_service/` : system-config, stockage sur une seule machine
- `src/kernel/scheduler/` : l’ordonnanceur, qui construit la liste des nœuds à partir des appareils enregistrés dans system-config
- `src/kernel/node_updater/src/backup/export.rs` : l’export de sauvegarde, qui refuse quand le document de Zone a plus d’un OOD
- `src/frame/control_panel/src/cluster_mgr.rs` : les informations de cluster du panneau de configuration ; en lecture seule, sans entrée pour ajouter des nœuds
