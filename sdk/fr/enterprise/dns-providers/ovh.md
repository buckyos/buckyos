<!-- source: sdk/zh_CN/enterprise/dns-providers/ovh.md blob: ded6c132da527ec6d988f100a406114fdbea1d51 -->
# OVHcloud

Vérifié le 2026-11-22 d’après la documentation officielle ci-dessous, sans essai avec un vrai compte. Les trois points d’entrée exigent une connexion ; seule l’existence des pages a été confirmée. La page d’activation ne peut afficher qu’un seul lien : c’est celui de l’Europe.

## Conditions et coût

- La zone DNS (DNS zone) du domaine est chez OVHcloud.
- La documentation officielle ne mentionne aucun frais pour l’API.
- Il y a trois points d’entrée ; utilisez celui de la région de votre compte. Ils ne sont pas interchangeables.

## Étapes

1. Ouvrez la page de votre région et connectez-vous :
   - Europe : <https://auth.eu.ovhcloud.com/api/createToken>
   - Canada et Asie-Pacifique : <https://auth.ca.ovhcloud.com/api/createToken>
   - États-Unis : <https://auth.us.ovhcloud.com/api/createToken>
2. Saisissez un nom (Script name), réglez « Validity » sur « Unlimited » et ne restreignez pas les IP.
3. Sous « Rights », ajoutez les règles ci-dessous, en remplaçant `example.com` par votre domaine (le nom de la zone DNS, pas un sous-domaine) :

   | Méthode | Chemin |
   | --- | --- |
   | GET | `/domain/zone/example.com/*` |
   | POST | `/domain/zone/example.com/*` |
   | PUT | `/domain/zone/example.com/*` |
   | DELETE | `/domain/zone/example.com/*` |

4. Cliquez sur « Create keys » et copiez les trois valeurs.

Le nœud n’appelle que les API d’enregistrements situées sous ce chemin et `refresh` ; il n’a pas besoin de `/domain/zone/example.com` lui-même. Les règles n’ont pas été essayées avec un vrai compte.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| Région | Le point d’entrée utilisé à l’étape 1 |
| Application key | AK |
| Application secret | AS |
| Consumer key | CK |

## Autorisations recommandées

N’utilisez pas `/*` : cela revient à donner tout le compte.

## Révocation et remplacement

Dans le panneau de contrôle OVHcloud, ouvrez cette clé sous « Identity and Access Management » > « API keys » et cliquez sur « Delete API key ». Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [First Steps with the OVHcloud APIs](https://docs.ovhcloud.com/en/guides/manage-and-operate/api/first-steps) (mis à jour le 2026-11-18)
