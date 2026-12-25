# Makes the key that signs an app's uploads to Google Play, and prints it as one
# secret: {"keystore": <PKCS#12 in base64>, "password": <text>}. Its alias is
# `upload`. infrastructure.cue runs this once and writes the result to Infisical.
# Google can reset a lost upload key, so nothing else keeps a copy.
set -eu
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
umask 077
password=$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')
openssl req -x509 -newkey rsa:4096 -nodes -days 10950 -subj "/CN=Rawkode Academy" \
	-keyout "$dir/key.pem" -out "$dir/cert.pem" 2>/dev/null
printf %s "$password" | openssl pkcs12 -export -name upload -passout stdin \
	-inkey "$dir/key.pem" -in "$dir/cert.pem" -out "$dir/upload.p12"
printf '{"keystore":"%s","password":"%s"}' "$(base64 <"$dir/upload.p12" | tr -d '\n')" "$password"
