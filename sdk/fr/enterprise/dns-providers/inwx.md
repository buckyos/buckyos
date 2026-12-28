<!-- source: sdk/zh_CN/enterprise/dns-providers/inwx.md blob: 0c151eefa1f7bdbb21b7668c252d57e2ec78ce0f -->
# INWX

**Non vérifié :** l’endroit où l’on crée les sous-comptes et le nom de l’autorisation DNS. Dans l’aide officielle, seul l’effet de Mobile-TAN sur l’API a été vérifié. Vérifié le 2026-11-22, sans essai avec un vrai compte. Le lien de la page d’activation ne mène qu’à la page d’accueil d’INWX.

## Conditions et coût

- Le domaine utilise les NS d’INWX.
- Coût non vérifié. Il existe un système de test gratuit, ote.inwx.com.

## Étapes

L’API d’INWX utilise le nom d’utilisateur et le mot de passe du compte ; il n’y a pas de jeton distinct.

1. Il est conseillé de créer un sous-compte qui ne peut gérer que le DNS, sans Mobile-TAN, réservé à BuckyOS.
2. Si vous utilisez le compte principal et que Mobile-TAN est activé, l’API demande aussi un code à usage unique : il faut saisir le Shared secret. Il n’est affiché qu’une fois, à l’activation de Mobile-TAN. Si vous ne l’avez pas noté, vous pouvez désactiver puis réactiver Mobile-TAN dans « Settings » > « Access details » (non vérifié).
3. Un même code à usage unique ne sert qu’une fois, et deux connexions doivent être espacées de 30 secondes ; c’est pourquoi un sous-compte sans Mobile-TAN est préférable.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| Nom d’utilisateur | Le nom d’utilisateur du sous-compte |
| Mot de passe | Le mot de passe du sous-compte |
| Shared secret (Mobile-TAN) | Seulement si Mobile-TAN est activé |

## Autorisations recommandées

Le mot de passe du compte principal permet tout, y compris acheter et vendre des domaines ; ne saisissez pas celui du compte principal.

## Révocation et remplacement

Changez le mot de passe du sous-compte, ou supprimez le sous-compte. Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [API et système de test](https://www.inwx.com/en/offer/api)
- [Mobile-TAN](https://kb.inwx.com/en-us/5-customer-details/70-what-is-the-mobile-tan-service-and-how-can-i-activate-it)
- Les limites sur les sous-comptes et les codes à usage unique proviennent d’une source tierce : [documentation INWX de DNSControl](https://github.com/StackExchange/dnscontrol/blob/main/documentation/provider/inwx.md)
