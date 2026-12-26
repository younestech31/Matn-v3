# Word mechanisms map — where Matn concepts will bind (phase 2 guide)

Slice 1 (2026-12-26) implements the variable, tafqit and freeze bindings as
`matn.*` commands in `crates/engine/src/cmd/matn.rs` (+ `matn/letters.rs`);
per-row implementation notes are appended below, and the decisions live in
`docs/adr/0001-matn-live-session-binding.md`. The rule for the next phase: every Matn feature must
land on a Word mechanism that already lives inside the live `Session`
(command registry in `crates/engine/src/cmd/`), never on a parallel text/XML
engine for the symbols.

All commands below are existing WordCraft `CommandSpec` ids, dispatched by
`Session::run(id, params)` — the same ids the ribbon, the CLI
(`wordcraft-cli run`/`commands`), the control channel and MCP use.

| مفهوم مَتْن | آلية Word / WordCraft | أوامر وملفات تقريبية (تحقق 2026-12-26 على SHA المصدر) |
|---|---|---|
| **متغيّر عقد** — ✅ منفَّذ (شريحة 1): `matn.fill` يملأ كل عناصر التحكم بالوسم، والقيمة تُسجَّل في خاصية `matn.vars` | (اسم طرف، مبلغ، تاريخ، رقم عقد…) يُملأ مرة ويظهر في كل المواضع | Content Control من نوع نصّي: `w:sdt` بـ `w:tag` (اسم برمجي) و`w:alias` (العنوان المعروض). بديل/مكمّل: خاصية مستند مخصّصة تُقرأ بحقل `DOCPROPERTY` | الإدراج والخصائص: `developer.plainText` / `developer.richText` (وسيطا `title`/`tag`)، `developer.properties` (`tag`، `title`، `control` للبحث بالوسم أو العنوان)، `developer.control` (استعلام صِرف). النموذج: `crates/doc/src/control.rs` (`ContentControl { tag, title, lock, kind }`). الخصائص: `insert.docProperty` (`crates/engine/src/cmd/tools/specs.rs`، للأسماء المدمجة) وقراءة الخصائص المخصّصة في `crates/engine/src/cmd/references/properties.rs` (`doc_property`, `doc_property_arg`). الحفظ/القراءة DOCX: `crates/docx/tests/it/content_controls.rs` |
| **تفقيط مبلغ** (المبلغ الرقمي يُكتب بالأحرف) | Field format switches: `\* CardText` و`\* DollarText` مع مفاتيح الحالة (`\* Caps`, `\* Upper`, `\* FirstCap`) على حقل رقمي (`NUMWORDS` أو صيغة جدول `=A1 …`) — المسار الإنجليزي الحالي؛ العربي لاحقًا | التقييم: `crates/layout/src/fields.rs` (`NumFormat::CardinalText`/`DollarText`, `dollar_text`) و`crates/engine/src/cmd/table_formula.rs` (نفس المفاتيح لصيغ الجداول، بسقوف موثّقة في التعليقات: `CardText` حتى 999,999 مثلًا). الإدراج: `insert.field` (وسيطا `instr`/`result`) في `crates/engine/src/cmd/insert/items.rs`، وقائمة المفاتيح في حوار الحقل `crates/ui-egui/src/dialogs/dialogs_insert/field.rs`. **العربي غير موجود بعد** — المرحلة التالية تقرر: مفتاح حقل جديد أم مسار لغة على نفس الآلية؛ لا محرّك تفقيط موازٍ. **✅ منفَّذ (شريحة 1)**: أوامر `matn.setAmount` بأنواع `amount|area|count|date|year` وحالتي `nom|gen` — النص العربي (كلمات + أرقام) يُعرض داخل عنصر التحكم والقيمة الرقمية المعيارية في `matn.vars`؛ منفذ في `crates/engine/src/cmd/matn/letters.rs` باختبارات ذهبية من مرجع مَتْن |
| **بند جاهز** (فقرة نمطية قابلة لإعادة الاستعمال داخل العقد) | Quick Parts / Building Block (glossary) محفوظة في المستند نفسه، تُدرج كمحتوى، ويمكن لفّها بـ Rich Text Content Control | `insert.quickParts` (`save`/`insert`/`delete`، و`in: "document"` للحفظ داخل ملف المستند) و`insert.autoText` في `crates/engine/src/cmd/tools/specs.rs`؛ لفّ المحتوى: `developer.richText`، و`developer.buildingBlock` (معرض "Quick Parts") في `crates/engine/src/cmd/controls.rs`. النموذج: `BuildingBlock` في `crates/doc/src/review.rs`؛ اختبارات glossary في `crates/docx/tests/it/glossary.rs` |
| **أطراف العقد** (قائمة أطراف متكررة) | مساران متكاملان: (أ) Repeating Section Content Control لقائمة داخل المستند، (ب) Mail Merge لدمج سجلّات خارجية في حقول `MERGEFIELD` | (أ) `developer.repeatingSection` في `crates/engine/src/cmd/controls.rs` (عنصر `RepeatingSectionItem` لكل تكرار). (ب) عائلة `mailings.*` في `crates/engine/src/cmd/mailings.rs` و`mailings/{merge,recipients,filter,labels}.rs`: `mailings.recipients` (rows/csv)، `mailings.insertField`، `mailings.rules`، `mailings.preview`، `mailings.finish` |
| **مصحّح** / تدقيق (إملاء، عرض المشاكل، تطبيق اقتراح) | Proofing داخل الـ engine: كشف الأخطاء والاقتراحات كلها أوامر على الـ `Session` | `review.spelling`، `review.issues`، `review.suggestions`، `review.applySuggestion`، `review.addToDictionary`، `review.ignoreAll`، `review.proofing` (التدقيق أثناء الكتابة)، `review.language` — في `crates/engine/src/cmd/review.rs` و`crates/engine/src/cmd/review/proofing.rs`. محرّك اللغة: `wordcraft-proof` (من craft-libs) وحزم اللغة المدمجة وقت البناء (`CRAFT_I18N_DIR` / `CRAFT_PROOF_EMBED`) — العربية تحتاج حزم لغة، انظر `crates/engine/src/packs.rs` |
| **تحديث الحقول** بعد ملء المتغيرات (إعادة حساب النتائج: `DOCPROPERTY`، التفقيط، الترقيم…) | تحديث الحقول كأمر واحد على المستند، مع قفل/فتح الحقول (`w:fldLock`) | `references.updateFields` (`crates/engine/src/cmd/references/fields.rs`, `update_fields`)؛ و`fields.lock` / `fields.unlock` / `fields.toggleCode` / `fields.setCode` / `fields.next` في `crates/engine/src/cmd/fields.rs`. حقولٌ مقفلة تحتفظ بنتيجتها المخزّنة عند التحديث |
| **تجميد العقد بعد الاعتماد** (لا تعديل إلا بإلغاء الحماية) | Restrict Editing بوضع `readOnly` (`w:documentProtection w:edit="readOnly"`) + استثناءات `w:permStart/w:edGrp="everyone"` عند الحاجة + قفل عناصر التحكم نفسها (`w:lock`) دفاعًا ثانيًا | `review.restrict` في `crates/engine/src/cmd/protect.rs` (وسائط `mode: "readOnly"`, `password`, `stop: true` لإلغاء الحماية، `exception: "add"|"remove"|"removeAll"`؛ الإنفاذ داخل `Session::run` قبل/بعد الأمر). حالة الحماية في `crates/doc/src/settings.rs` (`protection`, `protect_hash`). قفل العنصر: `developer.properties` بوسيطَي `lockDelete`/`lockEdit` ← `ControlLock` (`sdtLocked`/`contentLocked`/`sdtContentLocked`) في `crates/doc/src/control.rs`. **✅ منفَّذ (شريحة 1)**: `matn.approve` يتحقق من خلوّ المتغيرات غير المملوءة، يسجّل الموقّع والوقت والمراجعة وبصمة SHA-256 لبتات DOCX المحفوظة **بأختام حفظ مطبّعة** في خصائص `matn.*`، ثم يجمّد عبر `review.restrict` بـ`readOnly`؛ `matn.verify` يعيد حساب البصمة على نسخة، و`matn.newVersion` يبدأ مراجعة جديدة (`-R2`) |

## ملاحظات للمرحلة التالية

- نقطة الدخول الوحيدة للربط هي أوامر مسجّلة جديدة (أو وسائط على أوامر قائمة)
  تُنفّذ داخل الـ `Session`؛ أيّ ميزة مَتْن لا تُخزَّن كحالة جانبية خارج المستند
  إلا إذا كانت الآلية الوُردية نفسها تقتضي ذلك (مثل مصدر سجلّات الـ mail merge).
- `wordcraft-cli` هو أداة التحقق الأسرع على Windows لهذه الخريطة:
  `wordcraft-cli commands` يسرد الأوامر، و`wordcraft-cli run <id> '<json>'`
  ينفّذ أيًّا منها على مستند headless.
- التحقق البنائي لهذه الروابط موجود أصلًا في اختبارات الـ crates نفسها
  (content controls، fields، protect، mailings، quick parts في `crates/engine/src/tests.rs`
  و`crates/docx/tests/it/`) — لم يُحذف منها شيء في مرحلة الـ bootstrap.
