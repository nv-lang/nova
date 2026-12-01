# -*- coding: utf-8 -*-
"""scripts/guards/check-novac-emitted-unique.py — двух ОПРЕДЕЛЕНИЙ с одним C-именем
в одном юните нет (план 274 §9.1д п.4).

ЧЕМ ЭТО НЕ `mangle-fixed-point`. Тот судит СУЩЕСТВОВАНИЕ имён оракула: символ,
который мы печатаем, обязан быть объявлен оболочкой или рантаймом. Здесь вопрос
обратный и про НАШИ имена: одно имя — одно определение. Совпадение двух наших
имён — не «символа нет», а «символов два», и первый страж такое пропускает по
построению.

КЛАСС УЖЕ СЛУЧАЛСЯ ДВАЖДЫ, и оба раза его нашёл clang, а не гейт: перегрузки по
ТИПАМ (2026-08-19: две `describe` печатались одним именем) и по РЕЖИМУ
(2026-08-21: `@ptr()` и `mut @ptr()`). План требует, чтобы страж приехал ВМЕСТЕ с
модулями, а не после первого дефекта: путь модуля входит в идентичность
декларации (§9.1д п.1-3), и до этого два модуля с одноимённой функцией дают одно
имя молча.

ЧТО СУДИТСЯ — два пространства, оба внутри одного юнита:
  * определения функций в НАШЕЙ приставке: `novac_...` с телом (строка кончается
    на `{`); прототип (`;`) определением не считается;
  * константы тегов `NOVAC_TAG_...`.

ЧЕГО ЗДЕСЬ НЕТ, и это замер, а не упущение: `typedef` C-типов. Оболочка объявляет
имя типа ДВАЖДЫ законно — предварительное `typedef struct X X;` и определение, — и
C11 повторный идентичный typedef разрешает. «Дважды» там не дефект; дефектом была
бы ДРУГАЯ структура под тем же именем, а это вопрос про тела, не про имена, и
страж, который путал бы одно с другим, хуже отсутствующего (проверено на первом же
прогоне: двадцать ложных находок в оболочке).

ЧТО НЕ СУДИТСЯ: имена рантайма и оболочки (их существование судит
mangle-fixed-point), локальные переменные, вызовы.

ЭМИССИЯ — ПАЧКОЙ (2026-12-02, №TBD): `novac emit` получает СПИСОК файлов и
печатает каждый юнит между маркерами `// novac:unit <path>` /
`// novac:unit-end <path>` — байт-в-байт то, что напечатал бы пофайловый запуск.
Страж делит фикстуры на min(8, ядер) пачек и платит разбор std ОДИН раз на пачку,
а не на файл (замер 2026-12-02: 3.2с на процесс `novac emit` одной фикстуры —
старт, разбор std, фронтенд; 338 фикстур по процессу на 4-ядерной CI-VM не
влезали в предел шага 542с, run 46751739499 — снятый пределом шаг ничего не
доказал, №475). Юнит без полной пары маркеров (пачку убили посреди) доигрывается
пофайловым запуском: обрыв пачки не даёт молчаливого пропуска — та же норма,
что NOVAC_BATCH=0 у дифф-раннера (274.2 §1б.1).

ШОВ САМОТЕСТА: `$2` — директория с готовыми `.c`-юнитами; тогда novac не
запускается вовсе. Без шва страж эмитит каждую `pos_*.nv` фикстуру и судит её
эмиссию — то есть ровно то, что уедет в компилятор.

$1 — корень репозитория; $2 — override: директория с `.c`.
"""
import collections
import concurrent.futures
import os
import pathlib
import re
import subprocess
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent / "lib"))
from novac_bin import novac_bin  # noqa: E402 -- #1607: the one door choosing Carina's binary

sys.stdout.reconfigure(encoding="utf-8", errors="replace", newline="\n")
sys.stderr.reconfigure(encoding="utf-8", errors="replace", newline="\n")

NAME = "check-novac-emitted-unique"

RE_FN_DEF = re.compile(r"^(?:static\s+)?[A-Za-z_][A-Za-z0-9_ *]*\b(novac_[A-Za-z0-9_]+)\s*\(")
RE_TAG = re.compile(r"\b(NOVAC_TAG_[A-Za-z0-9_]+)\b")

MARK_BEGIN = "// novac:unit "
MARK_END = "// novac:unit-end "


def judge(unit_name, text, bad):
    """Считает определения в одном юните и складывает находки в `bad`."""
    seen = collections.Counter()
    in_enum = False
    for n, line in enumerate(text.split("\n"), 1):
        code = line.split("//", 1)[0]
        m = RE_FN_DEF.match(code)
        if m and code.rstrip().endswith("{"):
            seen[("fn", m.group(1))] += 1
        # Теги перечисления объявляются внутри `enum { ... }`; вне него то же
        # написание — это ЧТЕНИЕ тега, а не объявление.
        if "enum" in code and "{" in code:
            in_enum = True
        if in_enum:
            for t in RE_TAG.findall(code):
                seen[("tag", t)] += 1
        if in_enum and "}" in code:
            in_enum = False
    total = sum(seen.values())
    for (space, name), cnt in sorted(seen.items()):
        if cnt > 1:
            bad.append(f"  {unit_name}: `{name}` определено {cnt} раза "
                       f"({space}) — одно имя, одно определение")
    return total


def emit_batch(novac, chunk):
    """Один процесс novac на пачку файлов (batch-emit, см. шапку)."""
    return chunk, subprocess.run([str(novac), "emit", *[str(f) for f in chunk]],
                                 capture_output=True, text=True,
                                 encoding="utf-8", errors="replace")


def split_batch(chunk, out):
    """Раскладывает stdout пачки по файлам: {str(path): юнит между маркерами}.

    Юнит засчитывается только с ПОЛНОЙ парой маркеров: процесс, убитый посреди
    юнита, оставляет обрыв без `unit-end`, и такой файл уходит в пофайловый
    доигрыш — частично напечатанный юнит не судится никогда.
    """
    known = {str(f) for f in chunk}
    texts = {}
    cur = None
    buf = []
    for line in out.split("\n"):
        if line.startswith(MARK_BEGIN) and line[len(MARK_BEGIN):] in known:
            cur = line[len(MARK_BEGIN):]
            buf = []
        elif (cur is not None and line.startswith(MARK_END)
              and line[len(MARK_END):] == cur):
            # println(c_text) напечатал юнит с финальным `\n` — он же разделил
            # юнит и маркер конца; возвращаем его, чтобы судимый текст был
            # байт-в-байт stdout пофайлового запуска.
            texts[cur] = "\n".join(buf) + ("\n" if buf else "")
            cur = None
            buf = []
        elif cur is not None:
            buf.append(line)
    lost = [f for f in chunk if str(f) not in texts]
    return texts, lost


def main():
    a = sys.argv + [""] * 3
    root = pathlib.Path(a[1] if a[1] else ".").resolve()
    bad = []
    units = names = 0

    if a[2]:
        for c in sorted(pathlib.Path(a[2]).rglob("*.c")):
            units += 1
            names += judge(c.name, c.read_text(encoding="utf-8", errors="replace"), bad)
    else:
        novac = novac_bin(root)  # #1607: the door (lib/novac_bin.py)
        fixtures = sorted((root / "novac" / "fixtures").rglob("pos_*.nv"))
        if not novac.is_file() or not fixtures:
            print(f"{NAME} ok: судить нечего (нет бинаря novac или фикстур)")
            return 0
        # ПАЧКОЙ ПО ЯДРАМ (2026-12-02, №TBD; сменила «процесс на фикстуру» от
        # 2026-10-06): по одному процессу на фикстуру страж платил разбор std
        # 338 раз (3.2с каждый) и на 4-ядерной CI-VM не влезал в предел 542с
        # (run 46751739499). Пачка платит разбор один раз; порядок судейства —
        # порядок фикстур, поэтому вывод и вердикт прежние.
        workers = max(1, min(8, os.cpu_count() or 1))
        chunks = [fixtures[i::workers] for i in range(min(workers, len(fixtures)))]
        texts = {}
        lost = []
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
            for chunk, r in pool.map(lambda c: emit_batch(novac, c), chunks):
                t, l = split_batch(chunk, r.stdout or "")
                texts.update(t)
                lost.extend(l)
        if lost:
            # Пачка оборвалась (убита или упала посреди списка): недопечатанные
            # файлы доигрываются пофайлово, как до 2026-12-02, — обрыв пачки
            # не даёт молчаливого пропуска (NOVAC_BATCH=0 у дифф-раннера).
            print(f"{NAME}: пачка оборвалась, доигрываю пофайлово: "
                  f"{len(lost)} файлов", file=sys.stderr)

            def emit_one(f):
                return f, subprocess.run([str(novac), "emit", str(f)],
                                         capture_output=True, text=True,
                                         encoding="utf-8", errors="replace")
            with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
                for f, r in pool.map(emit_one, lost):
                    if r.returncode == 0 and r.stdout:
                        texts[str(f)] = r.stdout
        for f in fixtures:
            text = texts.get(str(f))
            if not text:
                # Эмиссия не состоялась — это судит дифференциальный страж; здесь
                # такой юнит просто не участвует, и молчания нет: юнит посчитан.
                continue
            first = text.lstrip("\n").split("\n", 1)[0]
            if first.startswith('{"') or first.startswith("novac: "):
                # Отказ (диагностики JSON вместо C) или дверь («novac: cannot
                # read …»): C не напечатан — то же, что rc != 0 у пофайлового
                # запуска до 2026-12-02.
                continue
            units += 1
            names += judge(f.name, text, bad)

    if bad:
        print(f"{NAME}: FAIL — одно C-имя определено дважды в одном юните (274 §9.1д п.4):",
              file=sys.stderr)
        for b in bad[:15]:
            print(b, file=sys.stderr)
        print("  Это НЕ «символа нет» (то судит mangle-fixed-point), а «символов два».",
              file=sys.stderr)
        print("  Класс ловил clang дважды — перегрузки по типам и по режиму; путь",
              file=sys.stderr)
        print("  модуля входит в идентичность декларации, и без него два модуля с",
              file=sys.stderr)
        print("  одноимённой функцией дают одно имя молча.", file=sys.stderr)
        return 1

    print(f"{NAME} ok: юнитов эмиссии {units}, объявленных имён {names}, "
          f"повторов имени в юните 0")
    return 0


if __name__ == "__main__":
    sys.exit(main())
