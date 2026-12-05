import csv
import io


def parse_rows(text):
    return list(csv.DictReader(io.StringIO(text)))


def render_rows(rows):
    output = io.StringIO()
    writer = csv.DictWriter(output, fieldnames=list(rows[0]) if rows else [])
    writer.writeheader()
    writer.writerows(rows)
    return output.getvalue()
