#!/usr/bin/env python3
"""Synthetic education research data for the pilot rehearsal (M7).

Makes four linked CSV files with made-up students: no real person is described.
The same seed always gives the same files, so a rehearsal can be repeated and
its statistics compared. Usage: python3 synthetic_education_data.py OUT_DIR [N]
"""
import csv, random, sys
from pathlib import Path

out = Path(sys.argv[1]); out.mkdir(parents=True, exist_ok=True)
n = int(sys.argv[2]) if len(sys.argv) > 2 else 2000
rnd = random.Random(20261220)
schools = [f"S{i:02d}" for i in range(1, 13)]
grades = [6, 7, 8, 9]

students = []
for i in range(1, n + 1):
    ses = rnd.choice(["low", "middle", "high"])
    students.append({"student_id": f"ST{i:05d}", "school": rnd.choice(schools), "grade": rnd.choice(grades),
                     "gender": rnd.choice(["F", "M", "X"]), "ses": ses,
                     "first_language_english": rnd.random() < 0.8})
ses_effect = {"low": -4, "middle": 0, "high": 4}

with open(out / "students.csv", "w", newline="") as f:
    w = csv.DictWriter(f, fieldnames=list(students[0])); w.writeheader(); w.writerows(students)

with open(out / "attendance.csv", "w", newline="") as f:
    w = csv.writer(f); w.writerow(["student_id", "term", "days_present", "days_enrolled"])
    for s in students:
        for term in ("2025T1", "2025T2", "2025T3"):
            enrolled = rnd.randint(45, 55)
            rate = min(0.99, max(0.6, rnd.gauss(0.92 + ses_effect[s["ses"]] / 200, 0.05)))
            w.writerow([s["student_id"], term, round(enrolled * rate), enrolled])

scores = {}
with open(out / "assessments.csv", "w", newline="") as f:
    w = csv.writer(f); w.writerow(["student_id", "subject", "term", "score"])
    for s in students:
        ability = rnd.gauss(60 + ses_effect[s["ses"]], 10)
        scores[s["student_id"]] = ability
        for subject in ("math", "reading"):
            for term in ("2025T1", "2025T3"):
                score = ability + rnd.gauss(2 if term == "2025T3" else 0, 6)
                # About 3% of scores are missing, more often in low SES: a missingness exercise.
                if rnd.random() < (0.05 if s["ses"] == "low" else 0.02):
                    score = ""
                w.writerow([s["student_id"], subject, term, "" if score == "" else round(max(0, min(100, score)), 1)])

with open(out / "survey.csv", "w", newline="") as f:
    w = csv.writer(f); w.writerow(["student_id", "belonging_1_to_5", "lms_logins_per_week"])
    for s in students:
        belonging = min(5, max(1, round(rnd.gauss(3.4 + (scores[s["student_id"]] - 60) / 40, 0.9))))
        w.writerow([s["student_id"], belonging, max(0, round(rnd.gauss(5 + belonging, 2)))])
print(f"wrote 4 files for {n} synthetic students to {out}")
