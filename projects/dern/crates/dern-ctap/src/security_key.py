"""Embedded CTAP2 adapter. Standard output is a private pipe to Dern."""
import getpass
import json
import secrets
import sys
import warnings

from fido2 import cbor
from fido2.client import DefaultClientDataCollector, Fido2Client, UserInteraction
from fido2.hid import CtapHidDevice
from fido2.utils import websafe_decode, websafe_encode


class Prompt(UserInteraction):
    def prompt_up(self):
        print("Touch your security key.", file=sys.stderr)

    def request_pin(self, permissions, rp_id):
        warnings.simplefilter("error", getpass.GetPassWarning)
        return getpass.getpass("Security key PIN: ")

    def request_uv(self, permissions, rp_id):
        return True


def ceremony(client, rp, challenge, salt, register):
    key = b""
    request = dict(rpId=rp, challenge=challenge, userVerification="required",
                   timeout=90000, extensions={"prf": {"eval": {"first": salt}}})
    if register:
        created = client.make_credential({
            "rp": {"id": rp, "name": "Dern"},
            "user": {"id": secrets.token_bytes(32), "name": "Dern", "displayName": "Dern"},
            "challenge": secrets.token_bytes(32),
            "timeout": 90000,
            "authenticatorSelection": {"residentKey": "required", "userVerification": "required"},
            "pubKeyCredParams": [{"type": "public-key", "alg": -7}],
            "extensions": {"prf": {}},
        })
        credential = created.response.attestation_object.auth_data.credential_data
        key = cbor.encode(credential.public_key)
        request["allowCredentials"] = [{"type": "public-key", "id": credential.credential_id}]
    selection = client.get_assertion(request)
    if len(selection.get_assertions()) != 1:
        raise ValueError("ambiguous credential")
    auth = selection.get_response(0)
    if register and auth.raw_id != credential.credential_id:
        raise ValueError("credential changed")
    output = auth.client_extension_results.prf.results.first
    if len(output) != 32:
        raise ValueError("invalid PRF result")
    response = auth.response
    fields = [auth.raw_id, key, response.authenticator_data, response.signature, response.client_data]
    return output + json.dumps([websafe_encode(field) for field in fields]).encode()


if __name__ == "__main__":
    try:
        rp, challenge, salt, action = sys.argv[1:]
        devices = list(CtapHidDevice.list_devices())
        if len(devices) != 1:
            sys.exit("Connect exactly one compatible security key.")
        with devices[0] as device:
            client = Fido2Client(device, DefaultClientDataCollector("https://" + rp), Prompt())
            result = ceremony(client, rp, websafe_decode(challenge), websafe_decode(salt), action == "create")
            sys.stdout.buffer.write(result)
    except Exception:
        sys.exit("Security key operation failed. Check user verification and PRF support.")
