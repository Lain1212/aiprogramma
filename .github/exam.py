"""Сводит экзамен модели: таблица, ход каждого задания, сравнение с эталоном."""
import json
import os
import pathlib
import sys

BASELINE = pathlib.Path("src/agent/tests/exam/baseline.json")
# Модель случайна: два прогона подряд сами расходятся на несколько баллов.
ALLOWED = 10


def mean(numbers):
    numbers = list(numbers)
    return sum(numbers) / len(numbers) if numbers else 0


def load(folder):
    reports = [json.loads(path.read_text("utf-8")) for path in sorted(pathlib.Path(folder).rglob("exam-*.json"))]
    scores = {score["name"]: score for report in reports for score in report["scores"]}
    planned = [name for report in reports for name in report["planned"]]
    return reports, scores, [name for name in planned if name not in scores]


def verdict(score):
    if score["points"] == 0:
        return "**не сдано**"
    return "сдано" if len(score["attempts"]) == 1 else "со второго раза"


def table(scores, before):
    rows = [
        "| Задание | Итог | Баллы | Было | Шаги | Пустые | Вопросы | Время, с | Прочитано | Написано | Причина |",
        "|---|---|--:|--:|--:|--:|--:|--:|--:|--:|---|",
    ]
    for name, score in sorted(scores.items(), key=lambda item: (item[1]["theme"], item[0])):
        last = score["attempts"][-1]
        why = " / ".join(a["why"] for a in score["attempts"] if a["why"]).replace("|", "\\|").replace("\n", " ")
        old = before.get(name)
        cells = [
            f"{score['theme']}: {name}", verdict(score), score["points"], round(old["points"]) if old else "новое",
            last["steps"], last["wasted"], last["questions"], round(last["seconds"]), last["read"], last["written"], why[:220],
        ]
        rows.append("| " + " | ".join(map(str, cells)) + " |")
    return "\n".join(rows)


def story(score):
    parts = []
    for number, attempt in enumerate(score["attempts"], 1):
        result = "сдано" if attempt["passed"] else f"не сдано: {attempt['why']}"
        parts.append(f"Попытка {number}, {result}\n")
        parts += [f"{entry['at']:>5.0f} с  {entry['who']}: {entry['text']}" for entry in attempt["log"]]
        parts.append("")
    return "\n".join(parts).replace("```", "'''")


def main(folder):
    reports, scores, missing = load(folder)
    if not scores:
        sys.exit("Нет ни одного результата")
    before = json.loads(BASELINE.read_text("utf-8"))["tasks"]
    total = mean(score["points"] for score in scores.values())
    known = [name for name in scores if name in before]
    now, was = mean(scores[name]["points"] for name in known), mean(before[name]["points"] for name in known)
    passed = sum(score["points"] > 0 for score in scores.values())
    speeds = ", ".join(f"{report['speed']:.1f}" for report in reports if report["speed"])
    model = next((report["model"] for report in reports if report["model"]), "")
    text = [
        f"## Экзамен: {total:.0f} из 100", "",
        f"Сдано {passed} из {len(scores)}. Модель {model}, токенов в секунду на машинах: {speeds}.",
    ]
    if known:
        text.append(f"На тех же заданиях ({len(known)}) сейчас {now:.0f}, в эталоне {was:.0f}. Допустимо падение на {ALLOWED}.")
    if missing:
        text.append(f"**Не дошли до конца:** {', '.join(missing)}.")
    text += ["", table(scores, before), ""]
    log = "\n".join(f"### {name}\n\n```\n{story(score)}\n```\n" for name, score in sorted(scores.items()))
    failed = [item for item in sorted(scores.items()) if item[1]["points"] < 50]
    brief = "\n".join(
        f"<details><summary>{name}</summary>\n\n```\n{story(score)[:12000]}\n```\n</details>\n" for name, score in failed
    )
    fresh = {
        name: {"points": score["points"], "seconds": round(sum(a["seconds"] + a["warm"] for a in score["attempts"]))}
        for name, score in sorted(scores.items())
    }
    print("\n".join(text))
    print("Эталон из этого запуска:", json.dumps({"tasks": fresh}, ensure_ascii=False))
    for name, score in failed:
        print(f"\n=== {name}\n{story(score)}")
    pathlib.Path("exam.json").write_text(json.dumps(scores, ensure_ascii=False, indent=1), "utf-8")
    pathlib.Path("exam.md").write_text("\n".join(text) + "\n" + log, "utf-8")
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a", encoding="utf-8") as file:
            file.write("\n".join(text) + "\n### Где споткнулась\n\n" + brief)
    if missing:
        sys.exit("Экзамен прошёл не целиком")
    if known and now < was - ALLOWED:
        sys.exit(f"Стало хуже: было {was:.0f}, стало {now:.0f}")


main(sys.argv[1])
