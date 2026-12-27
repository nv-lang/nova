# SPDX-License-Identifier: MIT OR Apache-2.0
"""Render a completed Alula decision without exposing the TSV protocol."""
from datetime import datetime
from pathlib import Path
import re
import sys
from zoneinfo import ZoneInfo


def lines(path):
    if path.is_file():
        return path.read_text(errors="replace").splitlines()
    return []


def summary(run):
    fields = {}
    notice = ""
    for line in lines(run / "decision"):
        name, sep, value = line.partition("\t")
        if sep:
            fields[name] = value
        elif name:
            notice = name
    outcome = fields.get("next")
    total = fields.get("total", "")
    wave = fields.get("wave", "")
    slot = fields.get("slot", "")
    attempt = fields.get("attempt", "")

    def number(value):
        return re.fullmatch("[1-9][0-9]*", value)

    def heading(task, revision):
        title = lines(run / "plan" / (task + ".title"))
        label = "Задача " + task + (" из " + total if number(total) else "")
        if title:
            label += " — " + title[0]
        if number(wave) and number(revision):
            label = f"Волна {wave}, попытка {revision}. {label}"
        return label

    if outcome == "Replan":
        yield "Сборка приостановлена. Отложено задач — " + fields.get("deferred", "неизвестно") + "."
        shown = False
        if number(wave):
            for marker in sorted((run / ("wave-" + wave)).glob("task-*/deferred.tsv")):
                row = marker.read_text().strip().split("\t")
                if len(row) != 5 or not number(row[1]) or not number(row[2]):
                    continue
                _, task, revision, reason, _ = row
                shown = True
                yield heading(task, revision)
                folder = marker.parent / ("try-" + revision)
                if reason == "scope":
                    paths = []
                    for role in ("author", "reviewer"):
                        for line in lines(folder / (role + ".report")):
                            match = re.fullmatch(r"NEEDS_PATH ([\w./-]+)\s*", line)
                            if match:
                                paths.append(match[1])
                    if paths:
                        yield "Для исправления нужны файлы " + ", ".join(dict.fromkeys(paths)) + "."
                    else:
                        yield "Исполнителю нужны файлы за пределами задания."
                    yield "Координатору нужно проверить список файлов и продолжить с сохранённой правкой."
                else:
                    yield "Координатору нужно разобрать замечания и передать новое решение на независимое ревью."
        if shown:
            return
    if number(slot):
        yield heading(slot, attempt)
    if outcome == "ReadyForIntegrator":
        yield "Общая проверка пройдена. Следующий шаг — личная приёмка интегратора."
    elif outcome == "Refused":
        yield "Рецензент отклонил исправление. Координатору нужно разобрать замечания. Сборка закрыта."
    elif not outcome:
        yield "Итог цикла не получен. Перед повтором нужно сверить журнал и выданные задания."
    elif notice:
        yield notice
    else:
        yield "Приёмка не подтверждена. Проверьте журнал последнего этапа."


if __name__ == "__main__":
    root = Path(sys.argv[1])
    timestamp = (root / "decision").stat().st_mtime
    stamp = datetime.fromtimestamp(timestamp, ZoneInfo("Europe/Moscow")).strftime("[%H:%M:%S]")
    for message in summary(root):
        print(stamp, message)
