# ELSYS Unite

Aplikasi pemodelan dan analisis sistem tenaga listrik berbasis Rust, dengan pustaka
Python untuk machine learning. Target utama: **berjalan lancar di PC spek rendah**
(acuan: AMD A4 dual-core + Radeon R3, RAM 8 GB DDR3, Windows).

Status: **Fase 1**, yaitu model jaringan, impor MATPOWER, dan Load Flow Newton-Raphson
lewat baris perintah. GUI, Short Circuit, QDS, dan pustaka Python menyusul (lihat roadmap
di dokumen arsitektur).

## Struktur

```
crates/
  elsys-model/     elemen jaringan (bus, cabang, generator) dan validasi
  elsys-io/        impor file kasus MATPOWER (.m)
  elsys-loadflow/  Ybus sparse + Newton-Raphson polar (faer sparse LU)
  elsys-cli/       program `elsys`
data/cases/        IEEE 14, 30, 118 bus (format MATPOWER)
data/reference/    hasil acuan PYPOWER untuk uji regresi
scripts/           skrip pembuat hasil acuan
```

## Menjalankan di Windows

1. Pasang Rust dari <https://rustup.rs> (pilih toolchain bawaan `x86_64-pc-windows-msvc`;
   installer akan menawarkan Visual Studio Build Tools, centang "Desktop development with C++").
2. Build sekali dalam mode rilis:

   ```
   cargo build --release
   ```

   Build pertama memakan beberapa menit di AMD A4 karena dependensi (faer) dikompilasi.
   Build berikutnya hanya mengompilasi ulang crate yang berubah.
3. Jalankan:

   ```
   target\release\elsys.exe loadflow data\cases\case14.m
   target\release\elsys.exe loadflow data\cases\case118.m --q-limits --branches
   ```

4. Uji:

   ```
   cargo test
   ```

## Setelan untuk PC spek rendah

| Setelan | Lokasi | Tujuan |
| --- | --- | --- |
| `jobs = 2` | `.cargo/config.toml` | Kompilasi tidak memakai seluruh RAM 8 GB |
| `debug = "line-tables-only"` | profil `dev` | Link lebih cepat dan hemat RAM |
| dependensi `opt-level = 2` saat debug | profil `dev` | Uji tetap cepat tanpa build rilis |
| `lto = "thin"`, `strip`, `panic = "abort"` | profil `release` | Biner kecil (~3 MB) dan cepat |
| faer tanpa `rayon` | `Cargo.toml` workspace | Satu solve = satu core, core lain bebas untuk GUI |
| Faktorisasi simbolik LU dipakai ulang | `elsys-loadflow` | Tiap iterasi hanya faktorisasi numerik |

Jika PC lebih kuat, naikkan `jobs` di `.cargo/config.toml`.

## Validasi

Hasil tegangan dibandingkan dengan PYPOWER 5.1 (port Python dari MATPOWER) yang dijalankan
pada file `.m` yang sama. Selisih maksimum yang diizinkan: 1e-6 p.u. untuk |V| dan 1e-4
derajat untuk sudut. Buat ulang file acuan dengan:

```
pip install pypower numpy
python scripts/make_reference.py data/cases data/reference
```

## Lisensi

Kode: MIT atau Apache-2.0. Data kasus IEEE di `data/cases/` berasal dari
[MATPOWER](https://github.com/MATPOWER/matpower) dan dikonversi dari arsip publik IEEE
(University of Washington Power Systems Test Case Archive).
