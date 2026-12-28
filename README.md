# Matn-v3 (مَتْن)

محرّر عقود لسطح مكتب **Windows فقط**، مبني على WordCraft بوصفه ركيزة التحرير.
الواجهة والمحرّك (الشريط، الصفحات، الأنماط، الجداول، الحقول، عناصر التحكّم، حماية التحرير…)
هي WordCraft كما هي؛ وخصائص مَتْن ستُسكَن لاحقًا داخل آليات Word نفسها
(Content Controls، Fields، Quick Parts، Restrict Editing، Proofing، Mail Merge) داخل الـ Session الحيّ،
لا بمحركات نصّ أو XML موازية.

> **Windows desktop only.** لا توجد أهداف توزيع macOS أو Linux أو FreeBSD أو Web/WASM في هذا المستودع.

Matn-v3 forks WordCraft as the editor substrate; Matn features will bind to Word mechanisms inside the live Session.

## الحالة الحالية — المرحلة الثانية

المرحلة الأولى (bootstrap) انتهت وأغلقت: المستودع نظيف وقابل للبناء على Windows فقط.
المرحلة الثانية تحتوي شريحة تنفيذية فعلية داخل محرك WordCraft (لا محركًا موازيًا)،
وتُغلق الآن على قالب رسمي واحد (`acte.docx`):

- أوامر `matn.*` مسجّلة في سجل الأوامر الأصلي تعمل على Content Controls وحقول
  التفقيط داخل الـ Session الحي (`matn.fill`، `matn.setAmount`، `matn.approve`،
  `matn.verify`، `matn.newVersion`، `matn.status`).
- التفقيط العربي جزء من مسار تقييم الحقول الأصلي (`\* MatnAmount`… عبر
  `references.updateFields`)، وقيمة المتغير النصية العادية مصدرها محتوى عنصر التحكم نفسه.
- اعتماد العقد يُجمّده داخل `Session::run` (لا فكّ تجميد إلا عبر `matn.newVersion`)،
  وبصمته النهائية SHA-256 لبتات DOCX المحفوظة الخارجية في طبقة SQLite للمكتب.
- القالب الرسمي `acte.docx` محوّل إلى `assets/templates/matn/acte.docx` مع manifest؛
  الأصل وبصمته لم يُمسّا. بقية القوالب تُحوّل واحدًا واحدًا لاحقًا.

انظر:

- الأصل والترخيص: [docs/ORIGIN.md](docs/ORIGIN.md)
- جرد ما حُذف وما بقي: [docs/inventory/bootstrap.md](docs/inventory/bootstrap.md)
- خطة إعادة التسمية (غير منفّذة): [docs/inventory/rename-plan.md](docs/inventory/rename-plan.md)
- خريطة آليات Word للمرحلة التالية: [docs/reverse-engineering/word-mechanisms-map.md](docs/reverse-engineering/word-mechanisms-map.md)
- تقرير المرحلة الثانية (ما نُفّذ/ما لم يُختبر/ما بقي): [docs/reverse-engineering/phase-2-report.md](docs/reverse-engineering/phase-2-report.md)
- قرارات التفقيط الحقلية والبصمة الخارجية وحارس الاعتماد: [docs/adr/0002-tafqit-fields-external-fingerprint.md](docs/adr/0002-tafqit-fields-external-fingerprint.md)
- قرار إبقاء مستكشف ملفات المكتب داخل WordCraft File (Backstage): [docs/adr/0003-wordcraft-backstage-office-explorer.md](docs/adr/0003-wordcraft-backstage-office-explorer.md)
- سياسة المزامنة مع upstream: [docs/upstream-sync.md](docs/upstream-sync.md)
- دليل مشغّل Matn (الأوامر وقاعدة المكتب والاعتماد والتحقق): [docs/matn.md](docs/matn.md)
- المساهمة والفحوص المحلية وقوالب طلبات الدمج: [CONTRIBUTING.md](CONTRIBUTING.md)

## الأصل

- المصدر: <https://github.com/storytold/wordcraft> (`main`)
- الـ SHA المأخوذ منه: `0b66abce45518e544b049e0ba55c3a2dcec84da6`
- الترخيص: **MIT OR Apache-2.0** — انظر [LICENSE-MIT](LICENSE-MIT) و[LICENSE-APACHE](LICENSE-APACHE) و[NOTICE](NOTICE) و[ATTRIBUTION.md](ATTRIBUTION.md).
  علامات ArtCraft التجارية أُزيلت من هذه النسخة المتفرّعة وفق سياسة الـ fork في
  `docs/brand/LICENSE-brand.txt` (انظر [docs/brand/README.md](docs/brand/README.md))؛ الهوية البصرية لـ Matn تأتي لاحقًا.

أسماء الـ crates الداخلية (`wordcraft-*`) والتطبيق (`apps/wordcraft`) بقيت كما هي في هذه المرحلة
عمدًا؛ إعادة التسمية مخططة في `docs/inventory/rename-plan.md` وليست منفّذة.

## البناء على Windows

المتطلبات: Rust (MSVC toolchain، الإصدار الأدنى في `[workspace.package] rust-version`)
وWindows SDK (لأيقونة/موارد الـ `.exe` وللـ packaging).

```powershell
cargo check -p wordcraft -p wordcraft-cli
cargo run -p wordcraft -- --sample
```

`cargo check` يعمل بلا `CRAFT_FONTS_DIR`/`CRAFT_I18N_DIR` (خطوط/لغات احتياطية)،
لكن بعض اختبارات الـ proofing والواجهة تحتاجها؛ وبناءات الـ release تطلبها.
التفاصيل في [AGENTS.md](AGENTS.md) وفي قسم «This repository» منه.

## التوزيع (Windows x64)

```powershell
pwsh packaging/windows/package.ps1 -Arch x64
```

ينتج في `dist\release`:

- `wordcraft-<version>-windows-x64.msi` — المثبّت (WiX)
- `wordcraft-<version>-windows-x64-portable.zip` — نسخة محمولة (`wordcraft.exe` + `wordcraft-cli.exe`)

التوقيع اختياري محليًا (شهادة `WINDOWS_CERTIFICATE` أو Azure Trusted Signing عبر `AZURE_*`)؛
التفاصيل في [docs/releasing.md](docs/releasing.md).
لا يوجد pipeline نشر آلي في مرحلة الـ bootstrap — الـ CI الوحيد هو فحص Windows في
[.github/workflows/ci.yml](.github/workflows/ci.yml) ولا ينشر شيئًا.

سكربت `-Arch arm64` بقي في `packaging/windows/package.ps1` للاستعمال المحلي الاختياري،
لكن لا وظيفة CI له في هذه المرحلة؛ الأولوية x64.

## الهيكل (المختصر)

- `apps/wordcraft` — تطبيق سطح المكتب (Windows).
- `apps/wordcraft-cli` — واجهة سطر الأوامر/headless (تحويل، فحص، تشغيل أوامر، MCP) — مفيدة للهندسة العكسية والأتمتة على Windows.
- `crates/engine` — الـ `Session` وسجلّ الأوامر (`CommandSpec`) وفهرس ميزات Word.
- `crates/doc`, `crates/docx`, `crates/docbin`, `crates/layout`, `crates/formats` — نموذج المستند وقراء/كتب الصيغ والتخطيط.
- `crates/ui-egui` — الواجهة (الشريط والصفحات والمربّعات الحوارية).
- `packaging/windows` — الـ MSI والنسخة المحمولة والتوقيع.
- `xtask` — أدوات الصيانة (`cargo xtask layers|assets|parity|...`).

الخريطة الكاملة للآليات ذات الصلة بمَتْن لاحقًا:
[docs/reverse-engineering/word-mechanisms-map.md](docs/reverse-engineering/word-mechanisms-map.md).
