<!-- source: sdk/zh_CN/enterprise/dns-providers/sakura.md blob: 33528a6cbe99da077bbb7ed808e7c56e6cea4945 -->
# DNS de SAKURA Cloud (さくらのクラウド)

Vérifié le 2026-11-22 d’après le manuel officiel ci-dessous, sans essai avec un vrai compte.

## Conditions et coût

- Le domaine a été ajouté au « DNS » de SAKURA Cloud et délégué aux NS qu’il fournit (`ns1.gslbN.sakura.ne.jp`, `ns2.gslbN.sakura.ne.jp`, où N est un nombre). Un domaine enregistré mais non délégué dans le mois peut être supprimé.
- Chaque zone DNS coûte 44 yens par mois (TTC) ; les requêtes sont gratuites.
- Il s’agit du DNS de « さくらのクラウド » (SAKURA Cloud), pas du DNS fourni avec さくらのドメイン.

## Étapes

1. Connectez-vous au panneau de contrôle et cliquez à gauche sur « APIキー » (clés d’API) > « APIキーの作成 » (créer une clé d’API).
2. Choisissez le type « リソース操作 » (opérations sur les ressources), saisissez un nom, réglez « アクセスレベル » (niveau d’accès) sur « 設定編集 » (modification des réglages) et laissez « サービスへのアクセス権 » (droits d’accès aux services) décoché.
3. Cliquez sur « 作成 » (créer) et notez アクセストークン (jeton d’accès) et アクセストークンシークレット (secret du jeton d’accès). Le second n’est affiché qu’une fois.

## À saisir sur la page d’activation

| Champ | À saisir |
| --- | --- |
| アクセストークン (Access token) | Étape 3 |
| アクセストークンシークレット (Access token secret) | Étape 3 |

## Autorisations recommandées

- « 設定編集 » est le niveau le plus bas qui permet de modifier les enregistrements DNS ; il ne permet pas les opérations qui changent la facturation.
- La clé vaut pour tout le projet ; aucune option pour la limiter à une zone DNS n’a été trouvée.
- Selon le manuel, les autorisations du panneau de contrôle ont été unifiées dans les politiques IAM, mais les APIキー se règlent toujours par アクセスレベル (niveau d’accès).

## Révocation et remplacement

Ouvrez la clé dans la liste « APIキー » et cliquez sur « APIキーの削除 » (supprimer la clé d’API). Pour le remplacement, voir la [présentation générale](README.md#remplacer-ou-révoquer-un-jeton).

## Liens officiels

- [APIキー](https://manual.sakura.ad.jp/cloud/api/apikey.html) (mis à jour le 2025-08-26)
- [アクセスレベル](https://manual.sakura.ad.jp/cloud/controlpanel/access-level.html)
- [DNS](https://manual.sakura.ad.jp/cloud/appliance/dns/index.html)
- [料金](https://cloud.sakura.ad.jp/products/dns/)
