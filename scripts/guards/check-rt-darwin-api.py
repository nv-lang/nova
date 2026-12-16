#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""scripts/guards/check-rt-darwin-api.py — C runtime (compiler-codegen/nova_rt)
calls a Linux-only API only where the compiler cannot reach it on Darwin.

# План/реестр: docs/plans/221.1-bug-sweep.md №TBD (bcd25f53f «Darwin arena
# portability»), Oracle 0.1.18, macOS ARM64 CI run 49620575373.

ПОЧЕМУ. fiber_arena.c компилируется на Darwin (`__linux__ || __APPLE__`), и
его ветка NOVA_GC_BOEHM — активная на macOS Oracle — звала Linux-only API:
pthread_getattr_np (нет в SDK), syscall(SYS_gettid) (макрос не определён) и
/proc/self/maps (нет файла; open вернул бы -1, и стек main выпал бы из GC
корней молча). Первый fatal error (ucontext.h) остановил TU раньше этих строк.

ЧТО ИМЕННО ПРОВЕРЯЕТСЯ (статически, по тексту; платформа запуска не важна):
  A. Linux-only вызовы и пути — pthread_getattr_np, pthread_attr_getstack,
     SYS_gettid, /proc/ -- не стоят на строке, активной на Darwin: хотя бы
     одна объемлющая условная директива обязана читаться как ложная там
     (`defined(__linux__)` без `__APPLE__`). Условие с неизвестным стражу
     макросом считается «может быть активно» -- красный, не молчит;
  B. Linux-only заголовки (<linux/...>, <sys/prctl.h>, epoll, eventfd,
     signalfd, timerfd, inotify, sendfile) -- то же правило;
  C. в fiber_arena.c В ТЕЛЕ своей функции, на строке, активной на Darwin,
     стоит каждый вызов порта корней GC: mach_vm_region( в запросе региона,
     запрос региона в обходе смежных entry, обход в толкании стека main и в
     native-стеках колбэка, pthread_get_stackaddr_np( в регистрации,
     pthread_main_np( в определении главного потока; и ни fprintf(, ни
     malloc( на пути отказа в теле колбэка (остановленный поток может
     держать замок stderr).

ЧЕГО НЕ ПРОВЕРЯЕТ: поведение -- границы guard-страницы, ответ
mach_vm_region, сами корни: это macOS-прогон после интеграции (носители
перечислены в bcd25f53f). Список A/B -- известные на сегодня имена, не весь
Linux API.

Запуск: check-rt-darwin-api.py [корень-репозитория]
Выход: 0 — зелёный; 1 — нарушение; 2 — страж сломан (нет fiber_arena.c).
"""
import re
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace", newline="\n")
sys.stderr.reconfigure(encoding="utf-8", errors="replace", newline="\n")

NAME = "check-rt-darwin-api"
RT = Path("compiler-codegen/nova_rt")
FIBER_ARENA = RT / "fiber_arena.c"
DARWIN = {"__APPLE__", "__MACH__", "__aarch64__"}
# макросы, значения которых страж знает на Darwin (DARWIN); условие с иным
# именем -- «неизвестно»: его выставит сборка, и страж не делает вид, что понял
PLATFORM = DARWIN | {"__linux__", "__linux", "__unix__", "_WIN32", "_WIN64", "WIN32",
                     "__x86_64__", "__i386__", "__arm64__", "__CYGWIN__", "__EMX__"}

LINUX_ONLY = [
    ("nova_gc_push_registered_roots", re.compile(r"\bnova_gc_push_registered_roots\s*\(")),
    ("pthread_getattr_np", re.compile(r"\bpthread_getattr_np\b")),
    ("pthread_attr_getstack", re.compile(r"\bpthread_attr_getstack\b")),
    ("SYS_gettid", re.compile(r"\bSYS_gettid\b")),
    ("/proc/", re.compile(r"/proc/")),
    ("#include <linux/", re.compile(r'#\s*include\s*<linux/')),
    ("#include <sys/prctl.h>", re.compile(r'#\s*include\s*<sys/prctl\.h>')),
    ("#include <sys/epoll.h>", re.compile(r'#\s*include\s*<sys/epoll\.h>')),
    ("#include <sys/eventfd.h>", re.compile(r'#\s*include\s*<sys/eventfd\.h>')),
    ("#include <sys/signalfd.h>", re.compile(r'#\s*include\s*<sys/signalfd\.h>')),
    ("#include <sys/timerfd.h>", re.compile(r'#\s*include\s*<sys/timerfd\.h>')),
    ("#include <sys/inotify.h>", re.compile(r'#\s*include\s*<sys/inotify\.h>')),
    ("#include <sys/sendfile.h>", re.compile(r'#\s*include\s*<sys/sendfile\.h>')),
]
# (функция, вызов, что он держит): вызов обязан стоять В ТЕЛЕ функции, на
# строке, активной на Darwin. Одного наличия где-то в файле мало: мутация,
# убравшая вызов из толкания стека main при живом определении хелпера, first
# версия правила пропускала.
PORT_CALLS = [
    ("_nova_darwin_region_at", "mach_vm_region(", "регион по адресу из ядра"),
    ("_nova_darwin_stack_span", "_nova_darwin_region_at(", "обход смежных читаемых entry"),
    ("_nova_push_main_stack_vma", "_nova_darwin_stack_span(", "стек main читается у ядра"),
    ("_nova_gc_push_other_roots", "_nova_darwin_stack_span(", "native-стеки потоков читаются у ядра"),
    ("nova_fiber_arena_register_native_stack", "pthread_get_stackaddr_np(", "границы native-стека"),
    ("nova_fiber_arena_init", "pthread_main_np(", "главный поток"),
]
# отказ не может пройти через stdio: в колбэке остановлен thread с замком stderr
NO_STDIO_IN = [("_nova_darwin_roots_fail", "fprintf("), ("_nova_darwin_roots_fail", "malloc("),
               ("_nova_gc_push_other_roots", "fprintf("), ("_nova_gc_push_other_roots", "malloc("),
               ("_nova_push_main_stack_vma", "fprintf(")]


def strip_comments(text):
    text = re.sub(r"/\*.*?\*/", lambda m: re.sub(r"[^\n]", " ", m.group(0)), text, flags=re.S)
    return re.sub(r"//[^\n]*", "", text)


def eval_cond(expr, defs):
    """Условие #if из подмножества {defined(X), !, &&, ||, скобки} с известными
    платформенными макросами. True/False, иначе None (неизвестно)."""
    try:
        if not re.fullmatch(r"[A-Za-z0-9_!&|() \t]+", expr):
            return None
        names = set(re.findall(r"defined\s*\(\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)", expr)) | \
               set(re.findall(r"defined\s+([A-Za-z_][A-Za-z0-9_]*)", expr))
        if not names or not names <= PLATFORM:
            return None   # макрос, которого страж не знает: его выставит сборка
        out = []
        for m in re.finditer(r"defined\s*\(\s*(?P<name>[A-Za-z_][A-Za-z0-9_]*)\s*\)|"
                             r"defined\s+(?P<name2>[A-Za-z_][A-Za-z0-9_]*)|"
                             r"(?P<op>!|&&|\|\||[()])", expr):
            if m.group("name") or m.group("name2"):
                out.append(repr((m.group("name") or m.group("name2")) in defs))
            else:
                out.append({"!": " not ", "&&": " and ", "||": " or "}.get(m.group("op"), m.group("op")))
        joined = "".join(out)
        return bool(eval(joined, {"__builtins__": {}}, {})) if joined.strip() else None
    except (ValueError, SyntaxError):
        return None


def darwin_activity(lines):
    """На строку: True -- активна на Darwin (объемлющие условия не ложны там)."""
    out = []
    stack = []     # состояние текущей ветки на Darwin: True / False / None
    taken = []     # взята ли ветка в группе: True / False / None
    is_if = re.compile(r"#\s*(if|ifdef|ifndef)\b")
    is_endif = re.compile(r"#\s*endif\b")
    for raw in lines:
        s = raw.strip()
        m = re.match(r"#\s*(\w+)\s*(.*)$", s)
        if m:
            d, rest = m.group(1), m.group(2).strip()
            if d in ("if", "ifdef", "ifndef"):
                if d == "if":
                    st = eval_cond(rest, DARWIN)
                else:
                    nm = rest.split()[0] if rest.split() else ""
                    st = None if nm not in DARWIN else ((nm in DARWIN) != (d == "ifndef"))
                stack.append(st)
                taken.append(False if st is None else st)
            elif d == "elif" and stack:
                if taken[-1] is True:
                    stack[-1] = False
                else:
                    st = eval_cond(rest, DARWIN)
                    stack[-1] = st
                    taken[-1] = None if st is None else st
            elif d == "else" and stack:
                stack[-1] = None if taken[-1] is None else (not taken[-1])
            elif d == "endif" and stack:
                stack.pop()
                taken.pop()
        out.append(all(x is not False for x in stack) if stack else True)
    return out


def main(argv):
    root = Path(argv[1]) if len(argv) > 1 else Path(__file__).resolve().parents[2]
    if not (root / FIBER_ARENA).is_file():
        print(f"{NAME}: СЛОМАН — нет {FIBER_ARENA}", file=sys.stderr)
        return 2
    bad = []
    for f in sorted((root / RT).iterdir()):
        if f.suffix not in (".h", ".c") or not f.is_file():
            continue
        raw = f.read_text(errors="replace").split("\n")
        code = strip_comments("\n".join(raw)).split("\n")
        act = darwin_activity(raw)
        for i, line in enumerate(code):
            if not act[i]:
                continue
            for label, rx in LINUX_ONLY:
                if rx.search(line):
                    bad.append(f"A/B: {f.relative_to(root)}:{i + 1}: {label} на строке, активной на Darwin")
    fa_raw = (root / FIBER_ARENA).read_text(errors="replace").split("\n")
    fa_code = strip_comments("\n".join(fa_raw)).split("\n")
    fa_act = darwin_activity(fa_raw)
    def body(name):
        """[первая, последняя) строка тела функции `name` (до `}` в колонке 0)."""
        for i, l in enumerate(fa_code):
            if re.match(r"\s*(static\s+)?[A-Za-z_][A-Za-z0-9_ *]*\b" + re.escape(name) + r"\s*\(", l):
                # сигнатура может занимать несколько строк: тело открывается
                # первой `{` не глубже четырёх строк ниже, закрывается `}` в колонке 0
                opened = next((k for k in range(i, min(i + 4, len(fa_code))) if "{" in fa_code[k]), None)
                if opened is None:
                    continue
                for j in range(opened + 1, len(fa_code)):
                    if fa_code[j].startswith("}"):
                        return opened + 1, j
        return None
    for fname, call, what in PORT_CALLS:
        rng = body(fname)
        if rng is None:
            bad.append(f"C: fiber_arena.c: не найдено тело {fname}")
            continue
        if not any(call in l and fa_act[i] for i, l in enumerate(fa_code[rng[0]:rng[1]], rng[0])):
            bad.append(f"C: fiber_arena.c: в теле {fname} нет `{call}` на строке, активной на Darwin ({what})")
    # регистрация на Darwin: узел, не купленный из-за нехватки памяти, -- не
    # «потеря потока молча» (мутация `if (!nd) return;` поймана этим правилом)
    rng = body("nova_fiber_arena_register_native_stack")
    if rng is not None:
        for i, l in enumerate(fa_code[rng[0]:rng[1]], rng[0]):
            if re.search(r"if\s*\(\s*!nd\s*\)\s*return\s*;", l) and fa_act[i]:
                bad.append(f"C: fiber_arena.c:{i + 1}: поток остался без узла стека молча "
                           f"(out of memory at registration)")
    for fname, forbidden in NO_STDIO_IN:
        rng = body(fname)
        if rng is None:
            continue
        hits = [i for i, l in enumerate(fa_code[rng[0]:rng[1]], rng[0]) if forbidden in l and fa_act[i]]
        if fname == "_nova_gc_push_other_roots":
            # тело колбэка на Linux держит свой fprintf -- судим только ветку Darwin
            hits = [i for i in hits if fa_act[i]]
        if hits:
            bad.append(f"C: fiber_arena.c:{hits[0] + 1}: {forbidden} в теле {fname} (остановленный поток может держать замок stderr)")
    if bad:
        print(f"{NAME}: FAIL", file=sys.stderr)
        for b in bad:
            print("  " + b, file=sys.stderr)
        return 1
    print(f"{NAME} ok: Linux-only API только под условиями, ложными на Darwin; "
          f"корни GC fiber_arena.c на Darwin взяты из публичного SDK")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
