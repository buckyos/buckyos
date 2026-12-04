<!-- source: sdk/zh_CN/enterprise/dns-providers/desec.md blob: 2d8db457483059161863e58eaf256b07d8a113c7 -->
# deSEC

Vérifié le 2026-11-22 d’après la documentation officielle et le code source public de l’interface web, sans essai avec un vrai compte.

## Conditions et coût

- Le domaine a été ajouté à [desec.io](https://desec.io), et ses NS sont `ns1.desec.io` et `ns2.desec.org`.
- L’inscription est gratuite.
- deSEC signe le domaine avec DNSSEC. Pour activer DNSSEC, saisissez chez votre registraire les enregistrements DS qu’il vous fournit.

## Étapes

1. Connectez-vous à desec.io et ouvrez « Token Management ».
2. Créez un nouveau jeton (Generate New Token), saisissez un nom et laissez « Can create domains » et « Can delete domains » désactivés.
3. Dans les réglages avancés, laissez « Can manage tokens » désactivé, et laissez vides « Maximum age », « Maximum unused period » et les sous-réseaux clients.
4. Après l’envoi, copiez le jeton. Il n’est affiché qu’une fois.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| Token | Le jeton copié ci-dessus |

## Autorisations recommandées

Un jeton créé sur le site web peut modifier les enregistrements de tous les domaines du compte. Pour le limiter à un seul domaine, ajoutez-lui des politiques par l’API : d’abord un refus par défaut, puis une politique qui autorise ce domaine.

```bash
# Première politique : aucune écriture par défaut
curl -X POST https://desec.io/api/v1/auth/tokens/<token id>/policies/rrsets/ \
  -H "Authorization: Token <jeton autorisé à gérer les jetons>" -H "Content-Type: application/json" \
  -d '{"domain": null, "subname": null, "type": null}'
# Seconde politique : autoriser l’écriture sur example.com
curl -X POST https://desec.io/api/v1/auth/tokens/<token id>/policies/rrsets/ \
  -H "Authorization: Token <jeton autorisé à gérer les jetons>" -H "Content-Type: application/json" \
  -d '{"domain": "example.com", "subname": null, "type": null, "perm_write": true}'
```

Un jeton doté de ces politiques peut toujours lire tous les enregistrements du compte. Ces deux commandes sont écrites d’après les champs de la documentation officielle et n’ont pas été essayées.

## Révocation et remplacement

Supprimez le jeton dans « Token Management ». Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [Jetons et politiques](https://desec.readthedocs.io/en/latest/auth/tokens.html)
- [Domaines et TTL minimal](https://desec.readthedocs.io/en/latest/dns/domains.html)
