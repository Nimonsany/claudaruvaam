#!/usr/bin/env python3
"""Phase 3 end-to-end check against a running API.

Requires an admin bootstrapped with ADMIN_EMAIL / ADMIN_PASSWORD.
Usage: ADMIN_EMAIL=... ADMIN_PASSWORD=... python3 scripts/e2e_phase3.py
Optional: BASE_URL (default http://localhost:8080)
"""
import json, os, re, sys, time, urllib.request, urllib.error

BASE = os.environ.get("BASE_URL", "http://localhost:8080").rstrip("/")
stamp = int(time.time())

def call(method, path, token=None, body=None, expect=(200, 201)):
    req = urllib.request.Request(BASE + path, method=method,
        data=json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type": "application/json",
                 **({"Authorization": f"Bearer {token}"} if token else {})})
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            data = json.loads(resp.read() or b"{}")
            assert resp.status in expect, f"{method} {path} -> {resp.status}"
            return data
    except urllib.error.HTTPError as e:
        detail = e.read().decode(errors="replace")
        if e.code in expect:
            return json.loads(detail or "{}")
        raise AssertionError(f"{method} {path} -> {e.code}: {detail}") from e

def upload(token, data, expect=201):
    req = urllib.request.Request(BASE + "/api/uploads", method="POST", data=data,
        headers={"Content-Type": "image/png", "Authorization": f"Bearer {token}"})
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            assert resp.status == expect, f"upload -> {resp.status}"
            return json.loads(resp.read())
    except urllib.error.HTTPError as err:
        assert err.code == expect, f"upload -> {err.code}: {err.read()}"
        return {}

def reset_token(email):
    """Waits for the reset email to reach the stand-in mail server."""
    for _ in range(50):
        if os.path.exists("mail.log"):
            for line in open("mail.log", encoding="utf-8"):
                if not line.strip():
                    continue
                mail = json.loads(line)
                match = re.search(r"reset\?token=([0-9a-f]{64})", mail["text"])
                if mail["to"] == [email] and match:
                    return match.group(1)
        time.sleep(0.2)
    raise AssertionError("no reset email arrived")

def register(role):
    data = call("POST", "/api/auth/register", body={
        "email": f"e2e-{role}-{stamp}@example.com", "password": "password123",
        "full_name": f"E2E {role.title()}", "account_type": role})
    return data["token"]

def main():
    admin = call("POST", "/api/auth/login", body={
        "email": os.environ["ADMIN_EMAIL"], "password": os.environ["ADMIN_PASSWORD"]})["token"]
    seller, customer = register("seller"), register("customer")
    shop = call("POST", "/api/seller/shop", seller, {
        "name": f"E2E Shop {stamp}", "district": "Chitwan", "municipality": "Bharatpur",
        "phone": "9800000000", "street_address": "Main road"})
    call("POST", f"/api/admin/sellers/{shop['id']}/decision", admin, {"action": "approve"})
    categories = call("GET", "/api/categories")
    cats = categories.get("data", categories)
    product = call("POST", "/api/seller/products", seller, {
        "name": f"E2E Product {stamp}", "category_id": cats[0]["id"],
        "price_paisa": 100000, "stock": 5, "status": "active"})
    call("POST", f"/api/admin/products/{product['id']}/decision", admin, {"action": "approve"})
    page = call("GET", f"/api/shops/{shop['id']}")
    assert page["name"] == shop["name"] and page["product_count"] == 1 and "owner_id" not in page, page
    call("PATCH", "/api/seller/onboarding", seller, {"return_policy": "Seven days"})
    assert call("GET", f"/api/shops/{shop['id']}")["return_policy"] == "Seven days"
    print("seller, shop approval, product moderation: ok")

    delivery = {"full_name": "E2E Customer", "phone": "9800000001", "district": "Chitwan",
                "municipality": "Bharatpur", "street_address": "Ward 1"}
    quote = call("POST", "/api/checkout/quote", customer, {
        "items": [{"product_id": product["id"], "quantity": 1}], "delivery": delivery})
    assert quote["total_paisa"] > 0
    checkout = call("POST", "/api/checkout", customer, {
        "items": [{"product_id": product["id"], "quantity": 1}], "delivery": delivery,
        "payment_method": "cod", "idempotency_key": f"e2e-{stamp}-cod"})
    order = checkout["orders"][0]
    print("quote + COD checkout: ok, order", order["id"])

    for status in ("confirmed", "packed", "shipped", "out_for_delivery", "delivered"):
        call("PATCH", f"/api/seller/orders/{order['id']}/status", seller, {"status": status})
    timeline = call("GET", f"/api/orders/{order['id']}/timeline", customer)
    item_id = timeline["reviewable_items"][0]["order_item_id"]
    print("order lifecycle + timeline: ok")

    ret = call("POST", f"/api/orders/{order['id']}/returns", customer, {
        "reason": "damaged", "description": "Arrived damaged",
        "items": [{"order_item_id": item_id, "quantity": 1}]})
    rid = ret.get("id") or ret["return"]["id"]
    for action in ("approve", "received", "inspect"):
        call("POST", f"/api/seller/returns/{rid}/decision", seller, {"action": action})
    refunds = call("GET", "/api/admin/refunds", admin).get("data", [])
    refund = next(r for r in refunds if r.get("return_id") == rid)
    for action in ("approve", "process", "complete"):
        call("POST", f"/api/admin/refunds/{refund['id']}/decision", admin,
             {"action": action, "provider_ref": "E2E-REF"})
    print("return + refund: ok")

    dispute = call("POST", "/api/disputes", customer, {
        "order_id": order["id"], "type": "other", "description": "E2E dispute"})
    did = dispute.get("id") or dispute["dispute"]["id"]
    call("POST", f"/api/admin/disputes/{did}/decision", admin, {"action": "close"})
    print("dispute: ok")

    call("PATCH", "/api/seller/onboarding", seller, {
        "legal_name": "E2E Seller", "payout_method": "bank",
        "payout_account_name": "E2E Seller", "payout_account_number": "0123456789",
        "payout_bank_name": "E2E Bank"})
    earnings = call("GET", "/api/seller/earnings", seller)
    available = (earnings.get("balance") or {}).get("available_paisa", 0)
    assert available >= 0, f"refund on a held sale left a negative balance: {available}"
    if available >= 10000:
        payout = call("POST", "/api/seller/payout-requests", seller,
                      {"amount_paisa": min(available, 50000)})
        pid = payout.get("id") or payout["payout_request"]["id"]
        for action in ("approve", "paid"):
            call("POST", f"/api/admin/payouts/{pid}/decision", admin,
                 {"action": action, "provider_ref": "E2E-PAYOUT"})
        print("payout request + approval + paid: ok")
    else:
        print(f"payout leg skipped: available balance {available} paisa "
              "(settlement reserve not elapsed yet)")

    online = call("POST", "/api/checkout", customer, {
        "items": [{"product_id": product["id"], "quantity": 1}], "delivery": delivery,
        "payment_method": "esewa", "idempotency_key": f"e2e-{stamp}-esewa"})
    payment = online.get("payment") or {}
    if payment.get("form_url") and payment.get("fields", {}).get("signature"):
        print("eSewa initiation (signed form): ok")
        call("POST", f"/api/orders/{online['orders'][0]['id']}/cancel", customer, {})
    else:
        print("eSewa initiation not configured:", online.get("payment_error"))
    call("GET", "/api/admin/products", admin)
    window = {"starts_at": "2020-01-01T00:00:00Z", "ends_at": "2099-01-01T00:00:00Z"}
    sale = call("POST", "/api/admin/flash-sales", admin, {"title": "E2E sale", **window})
    call("PATCH", f"/api/admin/flash-sales/{sale['id']}", admin, {"title": "E2E sale 2", **window})
    call("GET", "/api/admin/flash-sales", admin)
    banner = call("POST", "/api/admin/banners", admin, {"title": "E2E banner"})
    call("PATCH", f"/api/admin/banners/{banner['id']}", admin, {"title": "E2E banner 2"})
    assert call("GET", "/api/home")["flash_sale"]["title"] == "E2E sale 2"
    print("admin products, flash sales, banners: ok")
    call("PUT", "/api/seller/location", seller, {"latitude": 27.68, "longitude": 84.43})
    near = call("GET", "/api/shops/near?lat=27.69&lng=84.43&radius_km=5")["data"]
    assert any(s["id"] == shop["id"] for s in near), "shop missing from nearby list"
    far = call("GET", "/api/shops/near?lat=28.2&lng=83.98&radius_km=5")["data"]
    assert not any(s["id"] == shop["id"] for s in far), "far shop listed as nearby"
    print("shops near me: ok")
    email = f"e2e-customer-{stamp}@example.com"
    call("POST", "/api/auth/password", customer, {"current_password": "wrong-pass", "new_password": "newpassword123"}, expect=(400,))
    call("POST", "/api/auth/password", customer, {"current_password": "password123", "new_password": "newpassword123"})
    call("POST", "/api/auth/login", body={"email": email, "password": "newpassword123"})
    call("POST", "/api/auth/login", body={"email": email, "password": "password123"}, expect=(401,))
    print("password change: ok")

    png = b"\x89PNG\r\n\x1a\n" + b"0" * 64
    url = upload(seller, png)["url"]
    with urllib.request.urlopen(BASE + url, timeout=30) as resp:
        assert resp.read() == png and resp.headers["Content-Type"] == "image/png"
        assert resp.headers["X-Content-Type-Options"] == "nosniff"
    upload(seller, b"<svg onload=alert(1)>", expect=400)
    upload(customer, png, expect=404)  # customers have no shop
    call("PATCH", f"/api/seller/products/{product['id']}", seller, {"image_url": url})
    assert call("GET", f"/api/products/{product['id']}")["image_url"] == url
    print("photo upload: ok")

    time.sleep(1.1)  # sessions opened before the reset must end
    call("POST", "/api/auth/forgot", body={"email": "nobody@example.com"})
    call("POST", "/api/auth/forgot", body={"email": email})
    token = reset_token(email)
    call("POST", "/api/auth/reset", body={"token": "0" * 64, "password": "resetpass123"}, expect=(400,))
    call("POST", "/api/auth/reset", body={"token": token, "password": "resetpass123"})
    call("POST", "/api/auth/reset", body={"token": token, "password": "resetpass456"}, expect=(400,))
    call("GET", "/api/auth/me", customer, expect=(401,))
    call("POST", "/api/auth/login", body={"email": email, "password": "resetpass123"})
    print("forgot password: ok")
    print("E2E PASS")

if __name__ == "__main__":
    try:
        main()
    except (AssertionError, KeyError) as e:
        print("E2E FAIL:", e, file=sys.stderr); sys.exit(1)
