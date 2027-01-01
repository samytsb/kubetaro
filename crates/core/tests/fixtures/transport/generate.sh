#!/bin/sh
# Regenerates the test certificates of the transport tests (crates/core/tests/engine/transport_*.rs).
#
# Test-only material: every key here is a throwaway key generated for the tests, used
# against servers on 127.0.0.1 only. Run from this directory: `sh generate.sh`.
# Needs the `openssl` command line tool; certificates are valid for 100 years.
set -eu
DAYS=36500
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

key() { openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -out "$1" 2>/dev/null; }

ca() { # name subject -> name.pem (the CA key stays in the temp dir)
  key "$TMP/$1-key.pem"
  printf 'basicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign,cRLSign\nsubjectKeyIdentifier=hash\n' > "$TMP/$1.ext"
  openssl req -new -key "$TMP/$1-key.pem" -subj "$2" -out "$TMP/$1.csr"
  openssl x509 -req -in "$TMP/$1.csr" -signkey "$TMP/$1-key.pem" -days $DAYS \
    -extfile "$TMP/$1.ext" -out "$1.pem" 2>/dev/null
}

leaf() { # name ca subject extensions -> name.pem name-key.pem
  key "$1-key.pem"
  printf 'basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\n%s\n' "$4" > "$TMP/$1.ext"
  openssl req -new -key "$1-key.pem" -subj "$3" -out "$TMP/$1.csr"
  openssl x509 -req -in "$TMP/$1.csr" -CA "$2.pem" -CAkey "$TMP/$2-key.pem" -CAcreateserial \
    -CAserial "$TMP/$2.srl" -days $DAYS -extfile "$TMP/$1.ext" -out "$1.pem" 2>/dev/null
}

ca server-ca "/CN=kd-test server CA"
ca other-ca "/CN=kd-test unrelated CA"
ca client-ca "/CN=kd-test client CA"
leaf server server-ca "/CN=localhost" \
  "extendedKeyUsage=serverAuth
subjectAltName=DNS:localhost,IP:127.0.0.1"
leaf named-server server-ca "/CN=api.k8s.test" \
  "extendedKeyUsage=serverAuth
subjectAltName=DNS:api.k8s.test"
leaf client client-ca "/CN=witness-user/O=kd-test" "extendedKeyUsage=clientAuth"
leaf rotated-client client-ca "/CN=rotated-user/O=kd-test" "extendedKeyUsage=clientAuth"
