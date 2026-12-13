#!/usr/bin/env python3
# Recalcule, indépendamment du moteur Rust (hashlib seul, aucun secret), les vecteurs de l'audit v2 :
#   python3 generer-audit-v2.py
# écrit `entree-ia.txt` et `export-dossier-mixte.txt` dans ce dossier et affiche les empreintes
# citées par `tests/audit_v2_vecteurs.rs`. Les entrées sont écrites à la main d'après
# `docs/integrite/audit-v2.md` §3 (v2, acteur IA) et `audit-v1.md` §2 (v1, utilisateur et système),
# puis chaînées comme `audit-v1.md` §3 (la genèse reste celle de la version 1) :
#   empreinte_0 = SHA-256("sigma-books audit v1\n" + portée + "=" + identifiant)
#   empreinte_n = SHA-256(empreinte_{n-1} + entrée canonique n)
import hashlib, os

ici = os.path.dirname(os.path.abspath(__file__))
CABINET = "0193e0c2-7d1a-4c4e-9f00-1a2b3c4d5e6f"
DOSSIER = "0193e0c3-1111-4a2b-8c3d-000000000001"
ADMIN = "0193e0c4-aaaa-4bbb-8ccc-000000000001"
IA = "0193e0c7-1111-4111-8111-0000000000a1"
TACHE = "0193e0c8-2222-4222-8222-0000000000b2"
SESSION = "0193e0c5-0000-4000-8000-0000000000a1"
POLITIQUES = "526f827b79753f86d781ffa8dffaf6c9dd5f9c3374f69aa2115ca16c20885e90"
BROUILLON = "0193e0c9-3333-4333-8333-0000000000c3"

def sha(*parties):
    h = hashlib.sha256()
    for p in parties:
        h.update(p)
    return h.digest()

def entree_v1_utilisateur(rang, instant, action, ressource, politique, reauth, extra=""):
    return (
        "audit v1\nportee=dossier\n"
        f"cabinet={CABINET}\ndossier={DOSSIER}\nrang={rang}\ninstant={instant}\n"
        f"acteur={ADMIN}\nrole=administrateur\nsession={SESSION}\n"
        f"action={action}\nressource={ressource}\n"
        f"politique={politique}\npolitiques={POLITIQUES}\nreauthentification={reauth}\n"
        f"{extra}fin\n"
    )

def entree_v1_systeme(rang, instant, action, ressource, extra=""):
    return (
        "audit v1\nportee=dossier\n"
        f"cabinet={CABINET}\ndossier={DOSSIER}\nrang={rang}\ninstant={instant}\n"
        f"acteur=systeme\naction={action}\nressource={ressource}\n{extra}fin\n"
    )

def entree_v2_ia(rang, instant, action, ressource, politiques, extra=""):
    # `politique=` : une ou plusieurs, dans l'ordre croissant des octets, sans doublon.
    pol = "".join(f"politique={p}\n" for p in sorted(politiques))
    return (
        "audit v2\nportee=dossier\n"
        f"cabinet={CABINET}\ndossier={DOSSIER}\nrang={rang}\ninstant={instant}\n"
        f"acteur={IA}\ntache={TACHE}\n"
        f"action={action}\nressource={ressource}\n"
        f"{pol}politiques={POLITIQUES}\n{extra}fin\n"
    )

e1 = entree_v1_utilisateur(
    1, "2026-12-14T08:00:00.000001Z", "CreerDossier", f"dossier:{DOSSIER}",
    "s20-creer-dossier", "non", f"champ=nom\napres=SARL Téranga = Dakar\n",
)
e2 = entree_v1_systeme(
    2, "2026-12-14T08:30:00.000002Z", "AnalyserPiece", f"dossier:{DOSSIER}",
    "motif=Analyse automatique de la pièce\ndonnee=piece\nvaleur=0193e0c9-4444-4444-8444-0000000000d4\n",
)
e3 = entree_v2_ia(
    3, "2026-12-14T09:15:30.250000Z", "ProposerAuBrouillard", f"brouillon:{BROUILLON}",
    ["adr0037-agent-ia-deux-actions"],
    "donnee=confiance\nvaleur=moyen\ndonnee=alertes\nvaleur=tiers_nouveau\n",
)
e4 = entree_v2_ia(
    4, "2026-12-14T09:15:31.000000Z", "LireContexteImputation", f"dossier:{DOSSIER}",
    ["adr0037-agent-ia-deux-actions", "adr0037-agent-ia-deux-actions-du-cabinet-de-la-tache"],
)
e5 = entree_v1_utilisateur(
    5, "2026-12-14T10:00:00.000000Z", "ExporterComplet", f"dossier:{DOSSIER}",
    "adr0016-audit-dossier", "oui",
)

portee = f"dossier={DOSSIER}"
empreintes = []
cur = sha(b"sigma-books audit v1\n", b"dossier", b"=", DOSSIER.encode())
genese = cur
entrees = [e1, e2, e3, e4, e5]
for e in entrees:
    cur = sha(cur, e.encode())
    empreintes.append(cur)

# Entrée IA isolée : celle de rang 4 (vecteur de lecture et de réécriture à l'identique).
open(os.path.join(ici, "entree-ia.txt"), "w", encoding="utf-8").write(e3)

# Export : en-tête v2 (au moins une entrée v2), annexe : acteurs triés par UUID croissant.
annexe = sorted([(ADMIN, "Awa Ndiaye"), (IA, "Assistant IA")])
sortie = "sigma-books export-audit v2\nportee=dossier\n"
sortie += f"cabinet={CABINET}\ndossier={DOSSIER}\n"
for e, h in zip(entrees, empreintes):
    sortie += e + f"empreinte={h.hex()}\n"
sortie += f"tete={empreintes[-1].hex()}\nnombre={len(entrees)}\nannexe-acteurs\n"
for a, n in annexe:
    sortie += f"acteur={a}\nnom={n}\n"
sortie += "fin-annexe\nfin-export\n"
open(os.path.join(ici, "export-dossier-mixte.txt"), "w", encoding="utf-8").write(sortie)

print("GENESE_DOSSIER =", genese.hex())
print("EMPREINTE_IA (entree-ia.txt, rang 3 de la chaine) =", empreintes[2].hex())
print("TETE =", empreintes[-1].hex())
for i, h in enumerate(empreintes, 1):
    print(f"empreinte_{i} =", h.hex())
print("\n== entree-ia.txt ==\n" + e3)
