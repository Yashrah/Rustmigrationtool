"""A deliberately small model of Wagtail's default Page.route behavior.

Reference: https://docs.wagtail.org/en/v5.2.3/reference/pages/model_recipes.html
Custom route overrides, sites, redirects, and HTTP rendering are out of scope.
"""
import json
import sys


def route(root, components):
    page = root
    for slug in components:
        page = next((child for child in page.get("children", []) if child["slug"] == slug), None)
        if page is None:
            return {"status": 404, "page_id": None}
    return {"status": 200, "page_id": page["id"]} if page["live"] else {"status": 404, "page_id": None}


if __name__ == "__main__":
    for line in sys.stdin:
        case = json.loads(line)
        print(json.dumps(route(case["tree"], case["path"]), ensure_ascii=False), flush=True)
