#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""scripts/guards/check-rt-wait-portability.py — слово ожидания OS-потока
(compiler-codegen/nova_rt/sync.h: `_nova_os_wait` / `_nova_os_wake`) обязано
выбирать механизм, который есть в ПУБЛИЧНОМ SDK каждой Tier-1 платформы.

# План/реестр: docs/plans/221.1-bug-sweep.md №TBD — отказ macOS ARM64 CI run
# 49597873654, job 152732697223 (Xcode 16.4), Oracle 0.1.18.

ПОЧЕМУ. Нативный hello на macOS падал дважды в одном классе «заголовок платформы
понят не по документации SDK»:
  1. `sync.h` вызывал `nanosleep` выше собственного `#include <time.h>`. На Darwin
     вызов без объявления создаёт неявное объявление — «первое использование», — и
     объявление с asm label в `_time.h:145` (`cannot apply asm label to function
     after its first use`) больше не применяется. На Linux/glibc этого не видно:
     объявление там без метки.
  2. Ветка Darwin включала `<sys/ulock.h>` и звала `__ulock_wait` / `__ulock_wake`.
     Это частные символы libsystem_platform: заголовка в публичном SDK нет
     (`fatal error: sys/ulock.h file not found`), и объявлять их самим нельзя —
     ABI может смениться без предупреждения.

ЧТО ИМЕННО ПРОВЕРЯЕТСЯ (всё — статически, по тексту; платформа запуска не важна):
  A. в `compiler-codegen/nova_rt/*.{h,c}` нет незакомментированных `sys/ulock.h`
     и `__ulock_`;
  B. селектор `NOVA_OS_WAIT_NATIVE` в `sync.h` читается мини-оценщиком условий
     (`defined(X)`, `!`, `&&`, `||`) для четырёх наборов макросов:
       Darwin           -> NOVA_OS_WAIT_NATIVE_POLL   (существующий запасной
                                                         поллинг `nanosleep`);
       Linux + SYS_futex -> NOVA_OS_WAIT_NATIVE_LINUX;
       Win32            -> NOVA_OS_WAIT_NATIVE_WINDOWS;
       без всего        -> NOVA_OS_WAIT_NATIVE_POLL.
     Конструкция, которую оценщик не читает, — FAIL, а не зелёный: страж не имеет
     права молчать о том, чего не понял;
  C. в каждом файле `nova_rt` с живым вызовом `nanosleep(` вхождение
     `#include <time.h>` на каждой Tier-1 платформе (Darwin, Linux, Win32) стоит
     ВЫШЕ первого вызова — включение в другой ветке `#if` не считается
     (bench.h на Apple включал только <mach/mach_time.h>: тот же класс).
  D. рукав поллинга `_nova_os_wait` спит (nanosleep), берёт шаг только из
     `NOVA_OS_WAIT_POLL_STEP_NS` (литерал в рукаве — шаг, который спит одно,
     а списывает другое: 50 мкс против 50 мс, найдено, когда поллинг погнали
     принудительно на Linux) и держит дедлайн по часам `_nova_wait_clock_ns`,
     а не списыванием шагов (`-=`; 100 мс возвращались через 200: шаг в 50 мкс
     спит вдвое дольше номинала).

ЧЕГО НЕ ПРОВЕРЯЕТ: поведение ожидания во времени (нет потери пробуждения, доля CPU,
дедлайн) — это носители `thread_waiter_bounded.nv` и
`park_mutex_unlock_late_sleeper.nv`; то, что ветка действительно компилируется на
macOS — это CI macOS. Реальный компилятор здесь не запускается.

Запуск: check-rt-wait-portability.py [корень-репозитория]
Выход: 0 — зелёный; 1 — нарушение; 2 — страж сломан (нет файла/селектора).
"""
import re
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace", newline="\n")
sys.stderr.reconfigure(encoding="utf-8", errors="replace", newline="\n")

NAME = "check-rt-wait-portability"
RT = Path("compiler-codegen/nova_rt")
SYNC = RT / "sync.h"
PRIVATE = re.compile(r"sys/ulock\.h|__ulock_[a-z]+\b")

# платформа -> (набор определённых макросов, ожидаемая константа)
CASES = [
    ("Darwin", {"__APPLE__", "__MACH__", "__aarch64__"}, "NOVA_OS_WAIT_NATIVE_POLL"),
    ("Linux + SYS_futex", {"__linux__", "SYS_futex"}, "NOVA_OS_WAIT_NATIVE_LINUX"),
    ("Linux без SYS_futex", {"__linux__"}, "NOVA_OS_WAIT_NATIVE_POLL"),
    ("Win32", {"_WIN32", "_MSC_VER"}, "NOVA_OS_WAIT_NATIVE_WINDOWS"),
    ("ни одной известной платформы", set(), "NOVA_OS_WAIT_NATIVE_POLL"),
]


def strip_comments(text):
    """Убирает /* ... */ и // ... — судятся только живые строки."""
    text = re.sub(r"/\*.*?\*/", lambda m: re.sub(r"[^\n]", " ", m.group(0)), text, flags=re.S)
    return re.sub(r"//[^\n]*", "", text)


def find_selector(text):
    """Блок селектора: условная группа, внутри которой стоит
    `#define NOVA_OS_WAIT_NATIVE NOVA_OS_WAIT_NATIVE_<X>` (без суффикса), со
    всеми своими ветками. Возвращает список строк директив или None."""
    lines = text.split("\n")
    is_if = re.compile(r"#\s*(if|ifdef|ifndef)\b")
    is_endif = re.compile(r"#\s*endif\b")
    first = None
    for i, line in enumerate(lines):
        if re.match(r"#\s*define\s+NOVA_OS_WAIT_NATIVE\s+NOVA_OS_WAIT_NATIVE_", line.strip()):
            first = i
            break
    if first is None:
        return None
    # назад до открывающей #if этой группы
    depth = 0
    start = None
    for j in range(first - 1, -1, -1):
        if is_endif.match(lines[j].strip()):
            depth += 1
        elif is_if.match(lines[j].strip()):
            if depth == 0:
                start = j
                break
            depth -= 1
    if start is None:
        return None
    depth = 0
    for j in range(start, len(lines)):
        if is_if.match(lines[j].strip()):
            depth += 1
        elif is_endif.match(lines[j].strip()):
            depth -= 1
            if depth == 0:
                return lines[start:j + 1]
    return None


def eval_cond(expr, defs):
    """Оценивает условие `#if`/`#elif` из подмножества {defined(X), !, &&, ||, скобки}.
    Бросает ValueError на чём-либо ином."""
    if not re.fullmatch(r"[A-Za-z0-9_!&|() \t]+", expr):
        raise ValueError(expr)
    out = []
    for m in re.finditer(r"defined\s*\(\s*(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*\)|"
                         r"(?P<op>!|&&|\|\||[()])|(?P<bare>[A-Za-z_][A-Za-z0-9_]*)", expr):
        if m.group("name"):
            out.append(repr(m.group("name") in defs))
        elif m.group("op"):
            out.append({"!": " not ", "&&": " and ", "||": " or "}.get(m.group("op"), m.group("op")))
        else:
            raise ValueError(m.group("bare"))   # голый макрос — оценщик его не читает
    return bool(eval("".join(out), {"__builtins__": {}}, {}))


# макросы, значения которых страж знает на каждой платформе; условие с иным
# именем (NOVA_USE_LIBUV, __GNUC__ ...) — «неизвестно»: его выставляет сборка
PLATFORM_MACROS = set().union(*[defs for _, defs, _ in CASES]) | {
    "__x86_64__", "__aarch64__", "__i386__", "__arm64__", "__MACH__", "__unix__",
    "__linux", "__LINUX__", "__CYGWIN__", "__EMX__", "WIN32", "_WIN64", "__WIN32__"}


def cond_state(d, rest, defs):
    """True/False, когда условие читается и все его макросы известны на этой
    платформе; иначе None (неизвестно — выставит сборка)."""
    try:
        if d in ("ifdef", "ifndef"):
            name = rest.split()[0] if rest.split() else ""
            if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", name):
                return None
            if name not in PLATFORM_MACROS:
                return None
            return (name in defs) != (d == "ifndef")
        names = set(re.findall(r"defined\s*\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)", rest)) | \
               set(re.findall(r"defined\s+([A-Za-z_][A-Za-z0-9_]*)", rest))
        if not names or not names <= PLATFORM_MACROS:
            return None
        return eval_cond(re.sub(r"defined\s+([A-Za-z_][A-Za-z0-9_]*)", r"defined(\1)", rest), defs)
    except ValueError:
        return None


def activity(lines):
    """Для каждой строки — активна ли она на каждой платформе CASES:
    список словарей {метка платформы: True/False/None}, None = неизвестно."""
    out = []
    # стек условий: элемент = {метка: None | True | False} — состояние ветки
    stack = []
    # взята ли уже ветка в этой группе: {метка: True/False/None}
    taken = []
    cur_d = {}
    for raw in lines:
        s = raw.strip()
        m = re.match(r"#\s*(\w+)\s*(.*)$", s)
        if m:
            d, rest = m.group(1), m.group(2).strip()
            if d in ("if", "ifdef", "ifndef"):
                cur_d[d] = 1
                stack.append({lab: cond_state(d, rest, defs) for lab, defs, _ in CASES})
                taken.append({lab: (False if v is None else v)
                              for lab, v in stack[-1].items()})
            elif d == "elif":
                if stack:
                    for lab, defs, _ in CASES:
                        if taken[-1][lab] is True:
                            stack[-1][lab] = False
                        else:
                            v = cond_state("if", rest, defs)
                            stack[-1][lab] = v
                            taken[-1][lab] = (None if v is None else v)
            elif d == "else":
                if stack:
                    for lab in list(stack[-1]):
                        stack[-1][lab] = (None if taken[-1][lab] is None
                                          else not taken[-1][lab])
            elif d == "endif":
                if stack:
                    stack.pop()
                    taken.pop()
        out.append({lab: all(fr[lab] is not False for fr in stack) for lab, _, _ in CASES}
                   if stack else {lab: True for lab, _, _ in CASES})
    return out


def select(block, defs):
    """Возвращает значение `#define NOVA_OS_WAIT_NATIVE <X>` внутри блока."""
    chosen = None          # ветка, чьё условие сработало
    active = False         # выполняется ли текущая ветка
    taken = False          # сработала ли уже ветка этого #if
    for n, raw in enumerate(block):
        s = raw.strip()
        m = re.match(r"#\s*(\w+)\s*(.*)$", s)
        if not m:
            continue
        d, rest = m.group(1), m.group(2).strip()
        if n == 0:
            # открывающая #if группы — тоже ветка со своим условием
            active = eval_cond(rest, defs)
            taken = active
            continue
        if d in ("if", "ifdef", "ifndef"):
            raise ValueError("вложенная условная директива в селекторе: " + s)
        if d in ("elif", "else"):
            if d == "else":
                active = not taken
            else:
                active = not taken and eval_cond(rest, defs)
            taken = taken or active
        elif d == "define":
            if not active:
                continue
            m2 = re.match(r"NOVA_OS_WAIT_NATIVE\s+(NOVA_OS_WAIT_NATIVE_[A-Z]+)\s*$", rest)
            if m2:
                if chosen is not None:
                    raise ValueError("второе определение NOVA_OS_WAIT_NATIVE: " + s)
                chosen = m2.group(1)
        elif d not in ("endif", "include"):   # include прозрачен для выбора ветки
            raise ValueError("директива вне подмножества селектора: " + s)
    return chosen


def main(argv):
    try:
        root = Path(argv[1]) if len(argv) > 1 else Path(__file__).resolve().parents[2]
    except IndexError:
        root = Path(__file__).resolve().parents[2]
    if not (root / SYNC).is_file():
        print(f"{NAME}: СЛОМАН — нет {SYNC}", file=sys.stderr)
        return 2
    bad = []

    # A. частные символы libsystem_platform
    for f in sorted((root / RT).iterdir()):
        if f.suffix not in (".h", ".c") or not f.is_file():
            continue
        for n, line in enumerate(strip_comments(f.read_text(errors="replace")).split("\n"), 1):
            if PRIVATE.search(line):
                bad.append(f"A: {f.relative_to(root)}:{n}: частный заголовок/символ Darwin: "
                           f"{line.strip()}")

    # B. выбор ветки
    sync_raw = (root / SYNC).read_text(errors="replace")
    block = find_selector(sync_raw)
    if block is None:
        print(f"{NAME}: СЛОМАН — селектор NOVA_OS_WAIT_NATIVE не найден в {SYNC}",
              file=sys.stderr)
        return 2
    for label, defs, want in CASES:
        try:
            got = select(block, defs)
        except ValueError as e:
            bad.append(f"B: {label}: селектор не читается ({e})")
            continue
        if got != want:
            bad.append(f"B: {label}: NOVA_OS_WAIT_NATIVE = {got}, должно {want}")

    # C. <time.h> выше первого nanosleep — на КАЖДОЙ платформе, где и то и
    #    другое активны (включение в другой ветке #if не считается)
    for f in sorted((root / RT).iterdir()):
        if f.suffix not in (".h", ".c") or not f.is_file():
            continue
        raw = f.read_text(errors="replace").split("\n")
        text = strip_comments("\n".join(raw)).split("\n")
        act = activity(raw)
        for lab, _, _ in CASES[:4]:   # Tier-1: Darwin, Linux, Win32
            live = [i for i, l in enumerate(text)
                    if "nanosleep(" in l and act[i][lab]]
            if not live:
                continue
            inc = next((i for i, l in enumerate(raw)
                        if re.match(r'\s*#\s*include\s*<time\.h>', l) and act[i][lab]), None)
            if inc is None or inc > live[0]:
                bad.append(f"C: {f.relative_to(root)}:{live[0] + 1} [{lab}]: nanosleep вызывается, "
                           f"а #include <time.h> {'стоит ниже' if inc is not None else 'не активен/отсутствует'} "
                           f"(на Darwin это asm label после первого использования)")

    # D. шаг поллинга — ОДНА именованная константа: рукав `#else /* the poll */`
    #    функции _nova_os_wait читает NOVA_OS_WAIT_POLL_STEP_NS и не несёт
    #    своего наносекундного литерала (кроме числа наносекунд в секунде)
    m = re.search(r"#else\s*/\*\s*the poll:.*?#endif", sync_raw, flags=re.S)
    if not m:
        bad.append("D: рукав поллинга _nova_os_wait не найден в sync.h")
    else:
        arm = strip_comments(m.group(0))
        if "nanosleep(" not in arm:
            bad.append("D: рукав поллинга не спит (nanosleep) -- горячий цикл")
        if arm.count("_nova_wait_clock_ns()") < 2:
            bad.append("D: дедлайн поллинга читается не по часам (_nova_wait_clock_ns): "
                       "учёт по шагам уходит -- 100 мс возвращались через 200")
        if "-=" in arm:
            bad.append("D: рукав поллинга списывает шаг с дедлайна (`-=`): шаг спит дольше "
                       "своего номинала, учёт по шагам расходится с часами")
        if arm.count("NOVA_OS_WAIT_POLL_STEP_NS") < 1:
            bad.append("D: шаг поллинга -- не именованная константа NOVA_OS_WAIT_POLL_STEP_NS")
        literals = [x for x in re.findall(r"(?<![A-Za-z_0-9])[0-9]{5,}", arm)
                    if x != "1000000000"]
        if literals:
            bad.append(f"D: рукав поллинга несёт свой наносекундный литерал {sorted(set(literals))} "
                       f"(шаг {50 * 1000} нс списывал 50000000 -- ожидание в 1000 раз короче дедлайна)")

    if bad:
        print(f"{NAME}: FAIL", file=sys.stderr)
        for b in bad:
            print("  " + b, file=sys.stderr)
        return 1
    print(f"{NAME} ok: слово ожидания выбирает публичный механизм на всех Tier-1 "
          f"(Darwin/без futex -> poll), <time.h> выше nanosleep")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
