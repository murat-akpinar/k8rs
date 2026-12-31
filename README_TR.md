<p align="center">
  <img src="img/logo.png" alt="k8rs logo" width="240">
</p>

[![License: GPL v3](https://img.shields.io/badge/license-GPLv3-1e1e2e?style=flat-square&labelColor=1e1e2e&color=cba6f7)](LICENSE)
[![Built with Claude Code](https://img.shields.io/badge/built%20with-Claude%20Code-1e1e2e?style=flat-square&labelColor=1e1e2e&color=fab387)](https://claude.com/claude-code)
[![crates.io](https://img.shields.io/crates/v/k8rs?style=flat-square&labelColor=1e1e2e&color=f9e2af)](https://crates.io/crates/k8rs)
[![Rust](https://img.shields.io/badge/Rust-2024-1e1e2e?style=flat-square&labelColor=1e1e2e&color=dea584&logo=rust&logoColor=fff)](https://www.rust-lang.org)
[![ratatui](https://img.shields.io/badge/ratatui-0.30-1e1e2e?style=flat-square&labelColor=1e1e2e&color=a6e3a1)](https://ratatui.rs)
[![Kubernetes](https://img.shields.io/badge/Kubernetes-kube--rs-1e1e2e?style=flat-square&labelColor=1e1e2e&color=326CE5&logo=kubernetes&logoColor=fff)](https://kube.rs)

[🇬🇧 English](README.md) | [🇹🇷 Türkçe](README_TR.md)

# k8rs

Rust ve [ratatui](https://ratatui.rs) ile yazılmış, Kubernetes için bir terminal arayüzü.
Kümenin durumunu tek bakışta ve sade bir dille gösterir. Her görünümün yanında aynı
veriyi veren `kubectl` komutunu da gösterir; böylece kullanırken CLI'ı da öğrenirsiniz.

> k8rs kümenizi yalnızca siz onaylayınca değiştirir; `--read-only` ile hiçbir zaman değiştirmez.

![k8rs: altı sekme, filtre, describe görünümü ve yeniden başlatmadan önceki onay penceresi](img/tour-2.gif)

## Neden k8rs
- **Yalnızca durumu değil, neyin bozuk olduğunu söyler.** `CreateContainerConfigError` yazısının
  yanında "the ConfigMap no-such-config does not exist" der, yani hangi ConfigMap'in eksik olduğunu
  söyler. Önce terimleri bilmeniz gerekmez.
- **`kubectl` öğretir.** Her görünüm arkasındaki komutu gösterir; örneğin çöken bir pod'da
  `kubectl logs api -n demo --previous`. Kopyalayın ya da okuyarak öğrenin.
- **Değiştirmeden önce sorar.** Yeniden başlatmada önce Kubernetes'in `demo/web`'in 2 pod'unu
  yenileriyle değiştireceğini söyler, bunu dry-run ile dener ve `Enter`'a basmanızı bekler.

Arayüzün dili İngilizcedir.

## Özellikler
- **Overview:** context, Kubernetes sürümü, hazır/toplam node sayısı, faza göre pod sayıları, kümenin oluşturulma tarihi.
- **Sertifikalar:** kubeconfig'teki küme CA'sının ve istemci sertifikasının kalan günü; yeşil, sarı ya da kırmızı.
- **Nodes:** `kubectl get nodes -o wide` ile aynı sütunlar, ayrıntı penceresiyle.
- **Pods:** `kubectl get pods -A` ile aynı sütunlar, duruma göre renkli, `/` ile filtrelenebilir.
- **Problems:** neyin neden bozuk olduğu, sade bir dille.
- **Analysis:** drain güvenliği, kapasite, israf, sürüm ve sertifika raporları.
- **Resources:** iş yükleri, ağ, depolama, ayarlar, erişim ve olaylar; her tür için bir tablo.
- **Yakından bakma:** seçili nesnenin logları, olaylarıyla birlikte describe çıktısı ve YAML'ı; YAML'da gizli olabilecek değerler siz `v` tuşuna basana kadar gizli kalır.
- **Değişiklikler:** yeniden başlatma, ölçekleme, geri alma, düzenleme, pod silme, cordon, drain, CronJob'u askıya alma veya hemen çalıştırma ve sertifika isteği onaylama; her biri onayınızdan sonra yapılır ve denetim günlüğüne yazılır.
- **Pod'un içine:** bir konteynerde kabuk ve pod'un bir portunu bu bilgisayara yönlendirme; ikisi de denetim günlüğüne yazılır.
- **Öğretme:** alt satır her zaman eşdeğer `kubectl` komutunu gösterir.

## Ekran görüntüleri
| Overview: kümeye tek bakış | Nodes: `kubectl get nodes -o wide` gibi |
|---|---|
| ![Overview: kümeye tek bakış](img/screenshots/overview.png) | ![Nodes: kubectl get nodes -o wide gibi](img/screenshots/nodes.png) |
| Pods: duruma göre renkli | Problems: ne bozuk ve neden |
| ![Pods: duruma göre renkli](img/screenshots/pods.png) | ![Problems: ne bozuk ve neden](img/screenshots/problems.png) |
| Describe: durumun ne anlama geldiği | Loglar: canlı takip |
| ![Describe: durumun ne anlama geldiği](img/screenshots/describe.png) | ![Loglar: canlı takip](img/screenshots/logs.png) |
| YAML: `v` tuşuna kadar gizli değerler | Analysis: node drain için güvenli mi |
| ![YAML: v tuşuna kadar gizli değerler](img/screenshots/yaml.png) | ![Analysis: node drain için güvenli mi](img/screenshots/drain-safety.png) |
| Resources: her tür için bir tablo | Değişiklik: önce sorar, dry-run ile dener |
| ![Resources: her tür için bir tablo](img/screenshots/resources.png) | ![Değişiklik: önce sorar, dry-run ile dener](img/screenshots/restart.png) |

## Kurulum
Linux x86_64 için hazır dosyayı indirin; hiçbir şey derlenmez:

```sh
curl -fLO https://github.com/murat-akpinar/k8rs/releases/latest/download/k8rs-x86_64-unknown-linux-musl.tar.gz
curl -fLO https://github.com/murat-akpinar/k8rs/releases/latest/download/k8rs-x86_64-unknown-linux-musl.tar.gz.sha256
sha256sum -c k8rs-x86_64-unknown-linux-musl.tar.gz.sha256
tar -xzf k8rs-x86_64-unknown-linux-musl.tar.gz
install -Dm755 k8rs-x86_64-unknown-linux-musl/k8rs ~/.local/bin/k8rs
```

`sha256sum` çıktısı `OK` demeli ve `~/.local/bin` `PATH`'inizde olmalı.

Ya da derleyin; birkaç dakika sürer ve kararlı bir Rust araç zinciri gerekir (edition 2024):

```sh
cargo install k8rs --locked
```

Ya da kaynaktan:

```sh
cargo build --release --locked
cargo run --release --locked -- --help
```

Program `target/release/k8rs` olarak oluşur; `k8rs` diye çalıştırmak için `PATH`'inizdeki bir
dizine kopyalayın.

## İlk kullanım
```sh
k8rs --read-only        # etrafa bakın; hiçbir şey değiştirilemez
```

1. `1` Overview: küme sağlıklı mı, neyle ilgilenmek gerekiyor?
2. `4` Problems: bir satır seçin; ayrıntılar için `d`, loglar için `l`.
3. `?` bulunduğunuz ekranın tuşlarını listeler, `q` çıkar.

Ayarlar:
- **Renkler:** `--theme latte`, `frappe`, `macchiato` veya `mocha` (varsayılan). Seçiminiz
  `~/.config/k8rs/theme` dosyasında hatırlanır.
- **Editör:** `m`, `$KUBE_EDITOR`'ü açar; o yoksa `$EDITOR`'ü, o da yoksa `vi`'yi. Kendi penceresi
  olan bir editör, dosya kapanana kadar beklemelidir: `export EDITOR="code -w"`.

## Deneme kümesinde deneyin
Elinizde küme yok mu, ya da üzerinde deneme yapmak istemiyor musunuz? Docker,
[kind](https://kind.sigs.k8s.io) ve `kubectl` kuruluysa bu depodaki betik yerel bir küme kurar:

```sh
scripts/cluster.sh up          # tek node'lu küme, context'i kind-k8rs
scripts/cluster.sh seed        # çalışan, çöken, bekleyen ve tamamlanmış pod'lar
scripts/cluster.sh seed-extra  # isteğe bağlı: daha çok bozuk pod ve çoğu türden bir nesne
k8rs --context kind-k8rs
scripts/cluster.sh down        # deneme kümesini siler
```

`seed-extra` ayrıca Gateway API tanımlarını indirir; sürümü sabittir ve sağlama toplamı denetlenir.
Çöken pod'ların son durumlarını göstermesi bir iki dakika sürer.

## Küme seçme
k8rs kubeconfig'inizi `kubectl` ile aynı şekilde okur: `$KUBECONFIG` içindeki dosyaları,
o ayarlı değilse `~/.kube/config` dosyasını. `~/.kube` içindeki başka dosyalar
kendiliğinden alınmaz; onları aralarına `:` koyarak yazın.

```sh
export KUBECONFIG=~/.kube/config:~/.kube/other.yaml
k8rs                      # geçerli context
k8rs --context my-cluster # adıyla bir context
k8rs --read-only          # kümeyi hiç değiştirmez
```

k8rs içinde `x` bütün context'leri listeler ve seçtiğinize geçer. O listede `p` bir
context'i korumaya alır: adını yazana kadar orada değişiklik yapılamaz.

O listede `A`, `$KUBECONFIG`'e dokunmadan, yolunu yazdığınız bir kubeconfig dosyasını ekler.
Context'leri sizinkilerin altında, yanlarında dosyanın yoluyla durur; sonraki açılışta da oradadır.
k8rs her birine yalnızca o dosyayla bağlanır, bu yüzden iki dosya aynı adları kullanabilir. Dosya bir
giriş programı çalıştırıyorsa veya bir token dosyası gösteriyorsa, k8rs bunu gösterir ve önce sorar.
`D` dosyayı listeden çıkarır; dosyanın kendisi kalır. Kendi kubeconfig'iniz yoksa k8rs, eklenen
dosyalardan çalışan ilkiyle açılır.

## Güvenlik
- **Her değişiklik onay ister.** Pencere ne olacağını sade bir dille söyler. Pod silmek, node drain
  etmek, sertifika isteği onaylamak veya disk silen bir ölçekleme yapmak için adını da yazarsınız.
- **Hemen çalıştırma**, CronJob'un şablonundan hemen bir Job başlatır. Yaptığı iş geri alınamaz;
  k8rs onu kendiliğinden ikinci kez göndermez.
- **Önce dry-run yapılır.** API sunucusu değişikliği siz onaylamadan önce denetler; reddettiği
  gönderilmez. Drain bunu her pod için, onu çıkarmadan hemen önce yapar. Kabuk ve port yönlendirmenin dry-run'ı yoktur.
- **`--read-only`**, hangi tuşa basılırsa basılsın bütün değişiklikleri kapatır; kabuk ve port
  yönlendirme de buna dahildir.
- **Korunan context'lerde** (`x`, sonra `p`) değişiklikler kapalı başlar. Context'in adını yazınca,
  o context'ten ayrılana veya çıkana kadar açılır.
- **Eklenen kubeconfig dosyalarının** (`x`, sonra `A`) bütün context'leri korumalı başlar. k8rs
  yalnızca dosyanın yolunu ve korumasını kaldırdığınız context'in adını saklar; kimlik bilgisi
  saklamaz. Bilgisayardaki başka kullanıcıların okuyabildiği bir dosya için liste sizi uyarır.
- **Denetim günlüğü:** her deneme, reddedilen ve vazgeçilenler de dahil,
  `~/.local/state/k8rs/audit.log` dosyasına (veya `$XDG_STATE_HOME` altına) yazılır. Günlüğe
  yazılamıyorsa değişiklik yapılmaz.
- **Gizli değerler:** ortam değişkenleri, komutlar ve argümanları ile ConfigMap değerleri YAML
  görünümünde `v` tuşuna basana kadar gizlidir. Secret'lar için bir görünüm yoktur. Loglar olduğu
  gibi gösterilir.
- **Kimlik bilgileri** yalnızca kubeconfig'inizden ve eklediğiniz dosyalardan gelir. k8rs TLS doğrulamasını kendiliğinden hiçbir zaman kapatmaz.

## Kısayollar
`?` o anki ekranda çalışan tuşları gösterir.

**Her yerde**

| Tuş | İşlem |
|---|---|
| `1`-`6` | sekmeye git |
| `Tab` `Shift+Tab` | sonraki / önceki sekme |
| `j` `k` ya da `↓` `↑` | aşağı / yukarı git veya kaydır |
| `g` `G` | ilk / son satır veya en üst / en alt |
| `Enter` | seçili satırı aç |
| `Esc` | kapat veya filtreyi temizle |
| `x` | context (küme) değiştir |
| `:` | bir türe adıyla git, örneğin `:pvc`, `:deploy` ya da `:po` |
| `r` | hatadan sonra yeniden dene |
| `C` | `$` komutunu kopyala |
| `Y` | seçili nesnenin adını kopyala |
| `?` | yardım |
| `q` `Ctrl+C` | çıkış |

`C` ve `Y` ssh üzerinden de çalışır, ama terminalinizin OSC 52'ye izin vermesi gerekir, tmux'un da
(`set -g set-clipboard on`).

**Bakmak**

| Tuş | İşlem | Nerede |
|---|---|---|
| `/` | ada ya da etikete göre (`app=web`) filtrele | Nodes, Pods, Resources |
| `n` | namespace seç veya hepsi | Pods, Resources |
| `b` | yeniden başlatma sayısına, en yeniye ya da ada göre sırala | Pods |
| `P` | bu nesnenin podları, `Esc` geri döner | Nodes, Deployments, StatefulSets, DaemonSets, Jobs, Services, ServiceAccounts |
| `l` | loglar | Pods veya Problems'taki bir pod |
| `d` | describe | Nodes, Pods, Problems, Resources'taki çoğu tür |
| `y` | YAML | Nodes, Pods, Problems, Resources'taki çoğu tür |
| `←` `→` | önceki / sonraki tür veya rapor | Resources, Analysis |
| `Shift+←` `Shift+→` | önceki / sonraki grup | Resources |
| `/` | ara; `n` `N` sonraki / önceki eşleşme | log, describe ve YAML görünümü |
| `f` | canlı takip aç / kapat | log görünümü |
| `p` | önceki çalışma aç / kapat | log görünümü |
| `c` | konteyner seç veya hepsini birlikte oku | log görünümü |
| `T` | satırların zamanını göster / gizle | log görünümü |
| `S` | yalnız son 5m, 15m, 1h veya 24h, sonra yine hepsi | log görünümü |
| `v` | gizli değerleri göster / gizle | YAML görünümü, düzenlemenin değişiklikleri |
| `p` | context'i koru / korumayı kaldır | context listesi |
| `A` | kubeconfig dosyası ekle | context listesi |
| `D` | eklenen dosyayı listeden çıkar; dosya kalır | context listesi |

**Kümeyi değiştirmek** (`--read-only` ile kapalı)

| Tuş | İşlem | Nerede |
|---|---|---|
| `t` | rollout restart | Deployment, StatefulSet, DaemonSet veya pod'un sahibi |
| `s` | ölçekle | Deployment, StatefulSet veya pod'un sahibi |
| `u` | önceki sürüme dön | Deployment, Problems |
| `Delete` | pod'u sil | bir pod |
| `m` | `$EDITOR` ile düzenle; değişiklikler gönderilmeden önce gösterilir | Deployment, StatefulSet, DaemonSet veya pod'un sahibi |
| `e` | içinde kabuk aç | çalışan container'ı olan bir pod |
| `w` | bir portunu bu bilgisayara yönlendir veya bunu durdur | çalışan bir pod |
| `o` | cordon / uncordon | bir node |
| `i` | drain | bir node |
| `a` | sertifika isteğini onayla | Analysis, Certificates'ta bekleyen bir istek |
| `z` | askıya al / sürdür | bir CronJob |
| `h` | hemen çalıştır | bir CronJob |

Pencerelerde `Enter` onaylar, `Esc` vazgeçer.

## Yol haritası
- [x] Faz 1: Temel ve ekran tasarımı
- [x] Faz 2: Overview, Nodes ve Pods
- [x] Faz 3: Problems sayfası
- [x] Faz 4: Log, describe, YAML ve Resources sekmesi
- [x] Faz 5: Analysis raporları
- [x] Faz 6: Yazma işlemleri, kabuk ve port yönlendirme
- [x] Faz 7: Arama ve gezinme (arama, sıralama, etiket filtresi)
- [x] Faz 8: Loglarda zaman aralığı, kopyalama, CronJob işlemleri
- [x] Faz 9: Aynı anda birden fazla kubeconfig
- [x] Faz 10: Daha açık bulgular, tek namespace yetkisi olan kullanıcılar, budget bekleyen drain
- [x] Faz 11: Farklı yetkili kullanıcılar ve normal durumlar için testler

Ayrıntılar [docs/todo.md](docs/todo.md) dosyasında.

## Lisans
[GPL-3.0-or-later](LICENSE)
