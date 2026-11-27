"""Small satisfiability check for overlapping conditional input rules."""


def conditions_overlap(*rules):
    grouped = {}
    for rule in rules:
        for condition in rule.conditions:
            grouped.setdefault(condition.state_index, []).append(condition)
    for conditions in grouped.values():
        equal = {item.value for item in conditions if item.operator == "eq"}
        if len(equal) > 1:
            return False
        excluded = {item.value for item in conditions if item.operator == "ne"}
        if equal:
            value = next(iter(equal))
            if value in excluded or not all(_matches(item, value) for item in conditions):
                return False
            continue
        lower = [(item.value, item.operator == "gte") for item in conditions
                 if item.operator in ("gt", "gte")]
        upper = [(item.value, item.operator == "lte") for item in conditions
                 if item.operator in ("lt", "lte")]
        low_value = max((value for value, _ in lower), default=float("-inf"))
        high_value = min((value for value, _ in upper), default=float("inf"))
        low_inclusive = all(inclusive for value, inclusive in lower if value == low_value)
        high_inclusive = all(inclusive for value, inclusive in upper if value == high_value)
        if low_value > high_value:
            return False
        if low_value == high_value and not (low_inclusive and high_inclusive and low_value not in excluded):
            return False
    return True


def _matches(condition, value):
    return {
        "eq": value == condition.value,
        "ne": value != condition.value,
        "lt": value < condition.value,
        "lte": value <= condition.value,
        "gt": value > condition.value,
        "gte": value >= condition.value,
    }[condition.operator]
