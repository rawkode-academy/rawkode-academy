"""Check the fresh Scaleway quote before claiming any billable intent."""
import json
import os
import sys


def require(condition):
    if not condition:
        raise SystemExit("Unknown or unapproved price, option or commitment")


def nano_eur(money):
    require(money["currency_code"] == "EUR")
    units, nanos = money["units"], money["nanos"]
    require(type(units) is int and units >= 0)
    require(type(nanos) is int and 0 <= nanos < 10**9)
    return units * 10**9 + nanos


env = os.environ
offer, = [row for row in json.load(sys.stdin) if row["id"] == env["REVIEWED_OFFER_ID"]]
require(offer["name"] == "EM-A610R-NVMe" and offer["subscription_period"] == "monthly")
require(offer["enable"] is True and offer["stock"] in ("available", "low"))
require(env["REVIEWED_COMMITMENT"] == "one_month")
require(sum(c["period"] == "one_month" for c in offer["commitments_available"]) == 1)
option, = [row for row in offer["options"] if row["id"] == env["REVIEWED_OPTION_ID"]]
require(isinstance(option["private_network"], dict) and option["subscription_period"] == "monthly")
cost = nano_eur(option["price"])
if env["REVIEWED_OPTION_MODE"] == "included":
    require(option["enabled"] is True and cost == 0)
else:
    require(env["REVIEWED_OPTION_MODE"] == "paid")
    require(option["enabled"] is False and option["manageable"] is True)
# Charge the full catalog fee and monthly rate. Never assume discounts.
monthly = nano_eur(offer["price_per_month"])
require(0 < monthly and monthly + cost <= int(env["REVIEWED_MONTHLY_CENTS"]) * 10**7)
require(nano_eur(offer["fee"]) <= int(env["REVIEWED_SETUP_CENTS"]) * 10**7)
