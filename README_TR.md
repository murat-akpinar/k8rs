<p align="center">
  <img src="img/logo.png" alt="k8rs logo" width="240">
</p>

[![License: GPL v3](https://img.shields.io/badge/license-GPLv3-1e1e2e?style=flat-square&labelColor=1e1e2e&color=cba6f7)](LICENSE)
[![Built with Claude Code](https://img.shields.io/badge/built%20with-Claude%20Code-1e1e2e?style=flat-square&labelColor=1e1e2e&color=fab387)](https://claude.com/claude-code)
[![Status](https://img.shields.io/badge/status-alpha-1e1e2e?style=flat-square&labelColor=1e1e2e&color=f38ba8)](https://github.com/murat-akpinar/k8rs/releases)
[![crates.io](https://img.shields.io/crates/v/k8rs?style=flat-square&labelColor=1e1e2e&color=f9e2af)](https://crates.io/crates/k8rs)
[![Rust](https://img.shields.io/badge/Rust-2024-1e1e2e?style=flat-square&labelColor=1e1e2e&color=dea584&logo=rust&logoColor=fff)](https://www.rust-lang.org)
[![ratatui](https://img.shields.io/badge/ratatui-0.30-1e1e2e?style=flat-square&labelColor=1e1e2e&color=a6e3a1)](https://ratatui.rs)
[![Kubernetes](https://img.shields.io/badge/Kubernetes-kube--rs-1e1e2e?style=flat-square&labelColor=1e1e2e&color=326CE5&logo=kubernetes&logoColor=fff)](https://kube.rs)

[🇬🇧 English](README.md) | [🇹🇷 Türkçe](README_TR.md)

# k8rs

Rust ve [ratatui](https://ratatui.rs) ile yazılmış, Kubernetes için bir terminal arayüzü.
Kümenin durumunu tek bakışta ve sade bir dille gösterir. Her görünümün yanında aynı
veriyi veren `kubectl` komutunu da gösterir; böylece kullanırken CLI'ı da öğrenirsiniz.

> **Alfa.** v1 yapım aşamasında. k8rs kümenizi yalnızca siz onaylayınca değiştirir;
> `--read-only` ile hiçbir zaman değiştirmez.

![k8rs: altı sekme, filtre, describe görünümü ve yeniden başlatmadan önceki onay penceresi](img/tour.gif)

## v1 kapsamı
- **Overview:** context, Kubernetes sürümü, hazır/toplam node sayısı, faza göre pod sayıları, kümenin oluşturulma tarihi.
- **Sertifikalar:** kubeconfig'teki küme CA'sının ve istemci sertifikasının kalan günü; yeşil, sarı ya da kırmızı.
- **Nodes:** `kubectl get nodes -o wide` ile aynı sütunlar, ayrıntı penceresiyle.
- **Pods:** `kubectl get pods -A` ile aynı sütunlar, duruma göre renkli, `/` ile filtrelenebilir.
- **Problems:** neyin neden bozuk olduğu, sade bir dille.
- **Analysis:** drain güvenliği, kapasite, israf, sürüm ve sertifika raporları.
- **Resources:** iş yükleri, ağ, depolama, ayarlar, erişim ve olaylar; her tür için bir tablo.
- **Yakından bakma:** seçili nesnenin logları, olaylarıyla birlikte describe çıktısı ve YAML'ı; YAML'da gizli olabilecek değerler siz `v` tuşuna basana kadar gizli kalır.
- **Değişiklikler:** yeniden başlatma, ölçekleme, geri alma, düzenleme, pod silme, cordon, drain ve sertifika isteği onaylama; her biri onayınızdan sonra yapılır ve denetim günlüğüne yazılır.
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

## Derleme
Kararlı bir Rust araç zinciri gerekir (edition 2024).

```sh
cargo build --release --locked
cargo run --release --locked -- --help
```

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
| `r` | hatadan sonra yeniden dene |
| `?` | yardım |
| `q` `Ctrl+C` | çıkış |

**Bakmak**

| Tuş | İşlem | Nerede |
|---|---|---|
| `/` | ada göre filtrele | Pods, Resources |
| `n` | namespace seç veya hepsi | Pods, Resources |
| `l` | loglar | Pods veya Problems'taki bir pod |
| `d` | describe | Nodes, Pods, Problems, Resources'taki çoğu tür |
| `y` | YAML | Nodes, Pods, Problems, Resources'taki çoğu tür |
| `←` `→` | önceki / sonraki tür veya rapor | Resources, Analysis |
| `Shift+←` `Shift+→` | önceki / sonraki grup | Resources |
| `f` | canlı takip aç / kapat | log görünümü |
| `p` | önceki çalışma aç / kapat | log görünümü |
| `c` | konteyner seç | log görünümü |
| `v` | gizli değerleri göster / gizle | YAML görünümü, düzenlemenin değişiklikleri |
| `p` | context'i koru / korumayı kaldır | context listesi |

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

Pencerelerde `Enter` onaylar, `Esc` vazgeçer.

## Yol haritası
- [x] Faz 1: Temel ve ekran tasarımı
- [x] Faz 2: Overview, Nodes ve Pods
- [x] Faz 3: Problems sayfası
- [x] Faz 4: Log, describe, YAML ve Resources sekmesi
- [x] Faz 5: Analysis raporları
- [x] Faz 6: Yazma işlemleri, kabuk ve port yönlendirme
- [ ] Faz 7: Arama ve gezinme (arama, sıralama, etiket filtresi)
- [ ] Faz 8: Loglarda zaman aralığı, kopyalama, CronJob işlemleri
- [ ] Faz 9: Aynı anda birden fazla kubeconfig

Ayrıntılar [docs/todo.md](docs/todo.md) dosyasında.

## Lisans
[GPL-3.0](LICENSE)
