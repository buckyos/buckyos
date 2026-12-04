# Spider 库的共用样例

契约见 [Spider Library Protocol](<../../../../design/opendan/protocol/Personal Site Protocol.md>)。TS（`src/tools/buckyos-agent/lib/site/`）、花园模板、Desktop 的 mock、Rust 的测试读同一份，改契约时一起改。

| 文件 | 是什么 |
| --- | --- |
| `spider.json` | `_data/spider.json`：三个来源（一个接入失败）、一条开着的升级请求、两个花园的授权（一个带 `login`） |
| `feed.json` | `_data/feed/news-yahoo-co-jp.json`：三条文章（`type: article`，更正过的 `act` 是 `changed`），其中一条的标题和摘要带 HTML 标记（页面只当文字显示） |
| `article.json` | `_data/a/7eec8758d56a244a.json`：每种块各一个，含一张没取到的图；外壳带 `act` 和 `source.section: listing` |
| `reading.json` | `_data/reading.json` |
| `read_batch.json` | 花园页面上报的一批阅读记录（§3.6，HomeStation 读取接口的 `POST _read` 的正文） |

文章 id 是规范化网址 SHA-256 的前 16 位，和 `../reflow_vectors.json` 同一算法。FeedObject 和商品、订单、活动、邮件的校验与 ObjId 向量是 CYFS 标准对象的，在 cyfs-ndn（`ndn-lib` 的 `feedobj_tests.rs`、`record_tests.rs`）和 websdk（`tests/feed_object_vectors.json`、`tests/record_object_vectors.json`）。记录的样例是 `src/tools/buckyos-agent/site-sources/` 下的样板来源包（`shop-example`、`www-eventbrite-com`、`calendar-google-com`、`calendar-google-com-week`、`mail-google-com`）和它们的 `fixtures/`。
