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

## v1 kapsamı
- **Overview:** context, Kubernetes sürümü, hazır/toplam node sayısı, faza göre pod sayıları, kümenin oluşturulma tarihi.
- **Sertifikalar:** kubeconfig'teki küme CA'sının ve istemci sertifikasının kalan günü; yeşil, sarı ya da kırmızı.
- **Nodes:** `kubectl get nodes -o wide` ile aynı sütunlar, ayrıntı penceresiyle.
- **Pods:** `kubectl get pods -A` ile aynı sütunlar, duruma göre renkli, `/` ile filtrelenebilir.
- **Öğretme:** alt satır her zaman eşdeğer `kubectl` komutunu gösterir.

## Derleme
Kararlı bir Rust araç zinciri gerekir (edition 2024).

```sh
cargo build --locked
cargo run --locked -- --help
```

k8rs kubeconfig'inizi `kubectl` ile aynı şekilde okur.

## Lisans
[GPL-3.0](LICENSE)
