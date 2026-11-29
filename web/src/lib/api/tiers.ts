// Tiers d'un dossier (ADR 0031) : types, gardes et appels des routes `…/dossiers/{dossier}/tiers`
// (`crates/api/src/serveur/routes/tiers.rs`).
//
// L'interface affiche ce que l'API renvoie et rien de plus : les coordonnées bancaires ne sont
// lues que par une route à part que le serveur refuse à l'auditeur, les doublons et les différences
// de fusion sont des avertissements calculés par le serveur. Les gardes vérifient la forme de la
// réponse ; le serveur décide de tout le reste (droits, compatibilité du type et du compte
// collectif, conditions de l'archivage, de la fusion et de l'anonymisation).
//
// Valeurs personnelles (noms, courriels, numéros bancaires) : jamais dans une adresse, un stockage
// du navigateur ni un message d'erreur ; les erreurs ne gardent que leur code (`erreurs.ts`).

import type { ClientApi } from './client.ts';
import { curseurOuNul, estId, estObjet, tableauDe, type Objet } from './gardes.ts';
import type { Garde, Uuid } from './types.ts';

/** Types de moyens de contact (`TYPES_CONTACT` du serveur ; Tryton `contact_mechanism.py`). */
export const TYPES_CONTACT = [
	'telephone',
	'mobile',
	'fax',
	'courriel',
	'site_web',
	'autre'
] as const;

/** Étapes de l'anonymisation (`EtapeAnonymisation`, ADR 0031 point 7, amendement du 2026-11-28). */
export const ETAPES_ANONYMISATION = ['contact', 'complete'] as const;
export type EtapeAnonymisation = (typeof ETAPES_ANONYMISATION)[number];

/** En-tête d'un tiers (ligne de la liste et début de la fiche). */
export interface EnteteTiers {
	id: Uuid;
	/** Code auxiliaire : unique dans le dossier, immuable. */
	code: string;
	nom: string;
	/** Type du tiers (`client`, `fournisseur`…), tel que le serveur l'écrit. */
	type: string;
	compte_collectif: string;
	actif: boolean;
	/** Devise par défaut de saisie (ISO 4217), si le tiers en a une. */
	devise: string | null;
	assujetti_tva: boolean;
	soumis_retenue: boolean;
	/** Condition de règlement par défaut (identifiant), gérée par l'écran des échéances. */
	condition_reglement: string | null;
}

export interface PageTiers {
	tiers: EnteteTiers[];
	/** Curseur de la page suivante (`apres`), absent en fin de liste. */
	suite: string | null;
}

export interface IdentifiantTiers {
	id: Uuid;
	/** Type d'identifiant légal : un code du pack du pays du dossier. */
	type: string;
	valeur: string;
}

export interface AdresseTiers {
	id: Uuid;
	libelle: string | null;
	rue: string | null;
	code_postal: string | null;
	ville: string | null;
	region: string | null;
	pays: string | null;
}

export interface ContactTiers {
	id: Uuid;
	type: string;
	valeur: string;
	nom: string | null;
}

export interface CompteBancaireTiers {
	id: Uuid;
	/** Type du pack (RIB, IBAN, portefeuille, autre), tel que le serveur l'écrit. */
	type: string;
	numero: string;
	etablissement: string | null;
	devise: string | null;
}

/**
 * Avertissement non bloquant du serveur : doublon d'identifiant ou de numéro bancaire chez un
 * autre tiers, forme d'un courriel, noms ou identifiants différents lors d'une fusion.
 */
export interface AvertissementTiers {
	code: string;
	/** Type d'identifiant concerné. */
	type?: string;
	/** Ligne de la fiche concernée (contact, coordonnée bancaire). */
	ligne?: Uuid;
	/** Autres tiers du dossier qui portent la même valeur. */
	tiers?: Uuid[];
}

export interface FicheTiers extends EnteteTiers {
	/** Motif d'archivage (texte libre), effacé par la première étape de l'anonymisation. */
	motif_archivage: string | null;
	archive_le: string | null;
	identifiants: IdentifiantTiers[];
	adresses: AdresseTiers[];
	contacts: ContactTiers[];
	avertissements: AvertissementTiers[];
	/**
	 * Fusion non rompue dont ce tiers est la **source** (Tryton `replaced_by`, `party/party.py:76-78`,
	 * montré sur la fiche `party/view/party_form.xml:15-16`), sinon `null`. Seule une telle fusion se
	 * rompt.
	 */
	fusion: FusionActiveTiers | null;
	/** Sources des fusions non rompues dont ce tiers est la **cible**. */
	sources_fusion: Uuid[];
	/** Étapes d'anonymisation déjà faites : chacune est irréversible et ne se refait pas. */
	anonymisation: EtapeAnonymisation[];
}

/** Fusion non rompue lue sur la fiche de la source : son identifiant et le tiers cible. */
export interface FusionActiveTiers {
	id: Uuid;
	cible: Uuid;
}

export interface ComptesBancairesTiers {
	id: Uuid;
	comptes: CompteBancaireTiers[];
	avertissements: AvertissementTiers[];
}

/** Réponse d'une fusion ou de sa rupture. */
export interface ResultatFusion {
	/** Tiers source. */
	id: Uuid;
	cible: Uuid;
	fusion: Uuid;
	rompue: boolean;
	source_archivee: boolean;
	avertissements: AvertissementTiers[];
}

/**
 * Aperçu d'une fusion, **sans effet** : les avertissements que la fusion rendrait (`noms_differents`,
 * `identifiants_differents`), lus avant la confirmation comme Tryton les présente avant de remplacer
 * (`party/party.py:1191-1216`, `:1218-1225`).
 */
export interface ApercuFusion {
	/** Tiers source. */
	id: Uuid;
	cible: Uuid;
	avertissements: AvertissementTiers[];
}

/** Réponse d'une anonymisation : le tiers et ceux anonymisés avec lui (sources de ses fusions). */
export interface ResultatAnonymisation {
	id: Uuid;
	etape: EtapeAnonymisation;
	anonymises: Uuid[];
}

// --- Gardes ----------------------------------------------------------------------------------

const CODE_STABLE = /^[a-z0-9_]{1,64}$/;
/** Code d'un type d'identifiant du pack (majuscules, chiffres, tiret bas) ou d'un type du serveur. */
const CODE_TYPE = /^[A-Za-z0-9_]{1,64}$/;

const estChaine = (v: unknown): v is string => typeof v === 'string';
const estTypeCode = (v: unknown): v is string => typeof v === 'string' && CODE_TYPE.test(v);
/** Absent, `null` ou chaîne. */
const chaineOuNulle = (v: unknown): v is string | null | undefined =>
	v === undefined || v === null || typeof v === 'string';

function estEntete(v: unknown): v is EnteteTiers {
	return (
		estObjet(v) &&
		estId(v.id) &&
		estChaine(v.code) &&
		estChaine(v.nom) &&
		estTypeCode(v.type) &&
		estChaine(v.compte_collectif) &&
		typeof v.actif === 'boolean' &&
		chaineOuNulle(v.devise) &&
		typeof v.assujetti_tva === 'boolean' &&
		typeof v.soumis_retenue === 'boolean' &&
		chaineOuNulle(v.condition_reglement)
	);
}

/** Les champs facultatifs absents sont lus `null` : l'interface ne distingue pas les deux. */
function entete(v: EnteteTiers): EnteteTiers {
	return {
		id: v.id,
		code: v.code,
		nom: v.nom,
		type: v.type,
		compte_collectif: v.compte_collectif,
		actif: v.actif,
		devise: v.devise ?? null,
		assujetti_tva: v.assujetti_tva,
		soumis_retenue: v.soumis_retenue,
		condition_reglement: v.condition_reglement ?? null
	};
}

function estIdentifiant(v: unknown): v is IdentifiantTiers {
	return estObjet(v) && estId(v.id) && estTypeCode(v.type) && estChaine(v.valeur);
}

function estAdresse(v: unknown): v is AdresseTiers {
	return (
		estObjet(v) &&
		estId(v.id) &&
		['libelle', 'rue', 'code_postal', 'ville', 'region', 'pays'].every((c) => chaineOuNulle(v[c]))
	);
}

function estContact(v: unknown): v is ContactTiers {
	return (
		estObjet(v) && estId(v.id) && estTypeCode(v.type) && estChaine(v.valeur) && chaineOuNulle(v.nom)
	);
}

function estCompteBancaire(v: unknown): v is CompteBancaireTiers {
	return (
		estObjet(v) &&
		estId(v.id) &&
		estTypeCode(v.type) &&
		estChaine(v.numero) &&
		chaineOuNulle(v.etablissement) &&
		chaineOuNulle(v.devise)
	);
}

export function estAvertissement(v: unknown): v is AvertissementTiers {
	return (
		estObjet(v) &&
		typeof v.code === 'string' &&
		CODE_STABLE.test(v.code) &&
		(v.type === undefined || estTypeCode(v.type)) &&
		(v.ligne === undefined || estId(v.ligne)) &&
		(v.tiers === undefined || tableauDe(v.tiers, estId as Garde<string>))
	);
}

const estEtape = (v: unknown): v is EtapeAnonymisation =>
	(ETAPES_ANONYMISATION as readonly unknown[]).includes(v);

function estFusionActive(v: unknown): v is FusionActiveTiers {
	return estObjet(v) && estId(v.id) && estId(v.cible);
}

const texteOuNul = (v: string | null | undefined): string | null => v ?? null;

export function lireAdresse(a: AdresseTiers): AdresseTiers {
	return {
		id: a.id,
		libelle: texteOuNul(a.libelle),
		rue: texteOuNul(a.rue),
		code_postal: texteOuNul(a.code_postal),
		ville: texteOuNul(a.ville),
		region: texteOuNul(a.region),
		pays: texteOuNul(a.pays)
	};
}

/** Garde de la liste paginée : chaque en-tête est normalisé (facultatifs lus `null`). */
export const estPageTiers: Garde<PageTiers> = (v): v is PageTiers => {
	if (!estObjet(v) || !tableauDe(v.tiers, estEntete) || !curseurOuNul(v.suite)) return false;
	v.tiers = (v.tiers as EnteteTiers[]).map(entete);
	v.suite = v.suite ?? null;
	return true;
};

/** Garde de la fiche : mêmes normalisations que la liste. */
export const estFicheTiers: Garde<FicheTiers> = (v): v is FicheTiers => {
	if (
		!estEntete(v) ||
		!chaineOuNulle((v as unknown as Objet).motif_archivage) ||
		!chaineOuNulle((v as unknown as Objet).archive_le)
	) {
		return false;
	}
	const o = v as unknown as Objet;
	if (
		!tableauDe(o.identifiants, estIdentifiant) ||
		!tableauDe(o.adresses, estAdresse) ||
		!tableauDe(o.contacts, estContact) ||
		!tableauDe(o.avertissements, estAvertissement) ||
		!(o.fusion === null || estFusionActive(o.fusion)) ||
		!tableauDe(o.sources_fusion, estId as Garde<string>) ||
		!tableauDe(o.anonymisation, estEtape)
	) {
		return false;
	}
	Object.assign(o, entete(v), {
		motif_archivage: texteOuNul(o.motif_archivage as string | null | undefined),
		archive_le: texteOuNul(o.archive_le as string | null | undefined),
		adresses: (o.adresses as AdresseTiers[]).map(lireAdresse),
		contacts: (o.contacts as ContactTiers[]).map((c) => ({ ...c, nom: texteOuNul(c.nom) }))
	});
	return true;
};

export const estComptesBancaires: Garde<ComptesBancairesTiers> = (
	v
): v is ComptesBancairesTiers => {
	if (
		!estObjet(v) ||
		!estId(v.id) ||
		!tableauDe(v.comptes, estCompteBancaire) ||
		!tableauDe(v.avertissements, estAvertissement)
	) {
		return false;
	}
	v.comptes = (v.comptes as CompteBancaireTiers[]).map((c) => ({
		...c,
		etablissement: texteOuNul(c.etablissement),
		devise: texteOuNul(c.devise)
	}));
	return true;
};

export const estResultatFusion: Garde<ResultatFusion> = (v): v is ResultatFusion =>
	estObjet(v) &&
	estId(v.id) &&
	estId(v.cible) &&
	estId(v.fusion) &&
	typeof v.rompue === 'boolean' &&
	typeof v.source_archivee === 'boolean' &&
	tableauDe(v.avertissements, estAvertissement);

export const estApercuFusion: Garde<ApercuFusion> = (v): v is ApercuFusion =>
	estObjet(v) && estId(v.id) && estId(v.cible) && tableauDe(v.avertissements, estAvertissement);

export const estResultatAnonymisation: Garde<ResultatAnonymisation> = (
	v
): v is ResultatAnonymisation =>
	estObjet(v) &&
	estId(v.id) &&
	estEtape(v.etape) &&
	tableauDe(v.anonymises, estId as Garde<string>);

// --- Corps des requêtes ------------------------------------------------------------------------

/** Corps de `POST …/tiers` : `nom`, `type` et `compte_collectif` obligatoires. */
export interface CorpsCreationTiers {
	nom: string;
	type: string;
	compte_collectif: string;
	code?: string;
	devise?: string;
	assujetti_tva: boolean;
	soumis_retenue: boolean;
}

export interface CorpsIdentifiantTiers {
	type: string;
	valeur: string;
}

export interface CorpsAdresseTiers {
	/** Absent : la ligne est ajoutée ; présent : la ligne existante est conservée ou modifiée. */
	id?: string;
	libelle?: string;
	rue?: string;
	code_postal?: string;
	ville?: string;
	region?: string;
	pays?: string;
}

export interface CorpsContactTiers {
	id?: string;
	type: string;
	valeur: string;
	nom?: string;
}

/**
 * Corps de `POST …/tiers/{tiers}/modification` : un champ absent est conservé, `devise: null`
 * l'efface, une liste présente **remplace** la liste entière (une ligne existante absente est
 * retirée).
 */
export interface CorpsModificationTiers {
	nom?: string;
	type?: string;
	compte_collectif?: string;
	devise?: string | null;
	assujetti_tva?: boolean;
	soumis_retenue?: boolean;
	identifiants?: CorpsIdentifiantTiers[];
	adresses?: CorpsAdresseTiers[];
	contacts?: CorpsContactTiers[];
}

export interface CorpsCompteBancaire {
	id?: string;
	type: string;
	numero: string;
	etablissement?: string;
	devise?: string;
}

// --- Appels ----------------------------------------------------------------------------------

/** Taille d'une page de la liste (le serveur borne à 200 ; défaut 50). */
export const TAILLE_PAGE_TIERS = 100;

const base = (cabinet: Uuid, dossier: Uuid) => `/api/cabinets/${cabinet}/dossiers/${dossier}/tiers`;

const chemin = (cabinet: Uuid, dossier: Uuid, tiers: Uuid) => `${base(cabinet, dossier)}/${tiers}`;

/** Longueur maximale (en caractères) de la recherche : celle d'un nom, bornée par le serveur. */
export const RECHERCHE_TIERS_MAX = 200;

/** Caractère de contrôle ou de format : le serveur refuse la recherche qui en contient (400). */
const CARACTERE_REFUSE = /[\p{Cc}\p{Cf}]/u;

/**
 * Texte cherché : 1 à 200 caractères, sans caractère de contrôle ni de format (les mêmes bornes que
 * le serveur, qui décide). Confort de saisie : évite un aller-retour refusé.
 */
export function rechercheTiersValide(texte: string): boolean {
	const n = [...texte].length;
	return n >= 1 && n <= RECHERCHE_TIERS_MAX && !CARACTERE_REFUSE.test(texte);
}

/**
 * Filtres **serveur** de la liste (`GET …/tiers`). `q` : sous-chaîne sans casse du code ou du nom
 * seulement (jamais un motif) ; elle voyage dans la requête à l'API, jamais dans l'adresse de
 * l'interface ni dans un stockage du navigateur (donnée personnelle, VP17). `actif` : `true` les
 * actifs, `false` les archivés (Odoo `base/views/res_partner_views.xml:330`) ; `type` : un type de
 * tiers (choix Sigma).
 */
export interface FiltreServeurTiers {
	q?: string;
	actif?: boolean;
	type?: string;
}

/** Paramètres de la requête de liste, vérifiés avant de former l'adresse. */
export function parametresListeTiers(
	apres: string | null,
	limite: number,
	filtre: FiltreServeurTiers = {}
): string {
	if (!Number.isInteger(limite) || limite < 1 || limite > 200) throw new TypeError('limite');
	if (apres !== null && !estId(apres)) throw new TypeError('curseur');
	const paires = [`limite=${limite}`];
	if (apres !== null) paires.push(`apres=${apres}`);
	if (filtre.q !== undefined) {
		if (!rechercheTiersValide(filtre.q)) throw new TypeError('recherche');
		paires.push(`q=${encodeURIComponent(filtre.q)}`);
	}
	if (filtre.actif !== undefined) paires.push(`actif=${filtre.actif ? 'true' : 'false'}`);
	if (filtre.type !== undefined) {
		if (!CODE_STABLE.test(filtre.type)) throw new TypeError('type');
		paires.push(`type=${filtre.type}`);
	}
	return paires.join('&');
}

/**
 * Une page de tiers, triée par nom puis identifiant (ordre du serveur), filtrée par le serveur.
 * `apres` est le curseur reçu de la page précédente (valable même si le tiers du curseur ne répond
 * plus au filtre) : il est vérifié avant de former l'adresse.
 */
export function listerPageTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	apres: string | null = null,
	limite: number = TAILLE_PAGE_TIERS,
	filtre: FiltreServeurTiers = {}
): Promise<PageTiers> {
	return api.lire(
		`${base(cabinet, dossier)}?${parametresListeTiers(apres, limite, filtre)}`,
		estPageTiers
	);
}

/** Fiche d'un tiers, sans ses coordonnées bancaires. */
export function lireFicheTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	tiers: Uuid
): Promise<FicheTiers> {
	return api.lire(chemin(cabinet, dossier, tiers), estFicheTiers);
}

/** Création d'un tiers (administrateur, valideur) : la fiche créée est rendue (201). */
export function creerTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	corps: CorpsCreationTiers
): Promise<FicheTiers> {
	return api.muter('POST', base(cabinet, dossier), estFicheTiers, corps);
}

export function modifierTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	tiers: Uuid,
	corps: CorpsModificationTiers
): Promise<FicheTiers> {
	return api.muter('POST', `${chemin(cabinet, dossier, tiers)}/modification`, estFicheTiers, corps);
}

export function archiverTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	tiers: Uuid,
	motif: string
): Promise<FicheTiers> {
	return api.muter('POST', `${chemin(cabinet, dossier, tiers)}/archivage`, estFicheTiers, {
		motif
	});
}

export function desarchiverTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	tiers: Uuid
): Promise<FicheTiers> {
	return api.muter('POST', `${chemin(cabinet, dossier, tiers)}/desarchivage`, estFicheTiers, {});
}

/** Coordonnées bancaires : refusées à l'auditeur par le serveur (403). */
export function lireComptesBancaires(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	tiers: Uuid
): Promise<ComptesBancairesTiers> {
	return api.lire(`${chemin(cabinet, dossier, tiers)}/comptes-bancaires`, estComptesBancaires);
}

/** Remplace la liste entière des coordonnées bancaires ; le serveur alerte les administrateurs. */
export function modifierComptesBancaires(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	tiers: Uuid,
	comptes: CorpsCompteBancaire[]
): Promise<ComptesBancairesTiers> {
	return api.muter(
		'POST',
		`${chemin(cabinet, dossier, tiers)}/comptes-bancaires`,
		estComptesBancaires,
		{ comptes }
	);
}

/**
 * Fusion par lien de la source (`tiers`) dans la cible (administrateur, session fraîche : l'appelant
 * passe par `executerSensible`). Aucune écriture n'est réécrite.
 */
export function fusionnerTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	source: Uuid,
	cible: Uuid,
	motif: string
): Promise<ResultatFusion> {
	return api.muter('POST', `${chemin(cabinet, dossier, source)}/fusion`, estResultatFusion, {
		cible,
		motif
	});
}

/**
 * Aperçu de la fusion de `source` dans `cible`, **sans effet** (ni verrou, ni écriture, ni trace) :
 * administrateur seulement, sans session fraîche. Mêmes refus que la fusion (400, 404, 409
 * `fusion_chainee`).
 */
export function apercevoirFusionTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	source: Uuid,
	cible: Uuid
): Promise<ApercuFusion> {
	return api.lire(
		`${chemin(cabinet, dossier, source)}/fusion/apercu?cible=${cible}`,
		estApercuFusion
	);
}

/** Rupture de la fusion non rompue dont `source` est la source (administrateur, session fraîche). */
export function rompreFusionTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	source: Uuid,
	motif: string
): Promise<ResultatFusion> {
	return api.muter(
		'POST',
		`${chemin(cabinet, dossier, source)}/fusion/rupture`,
		estResultatFusion,
		{ motif }
	);
}

/** Anonymisation, étape `contact` ou `complete` : irréversible (administrateur, session fraîche). */
export function anonymiserTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	tiers: Uuid,
	etape: EtapeAnonymisation
): Promise<ResultatAnonymisation> {
	return api.muter(
		'POST',
		`${chemin(cabinet, dossier, tiers)}/anonymisation`,
		estResultatAnonymisation,
		{ etape }
	);
}

/**
 * Motifs de refus des routes de tiers et leur statut (422 : refus de forme ; 409 : conflit
 * d'état). Chacun a son message (`saisie.motif.<motif>`) ; les tests le vérifient en passant par
 * `traduireReponse`, et contre `erreur.rs` quand les sources du serveur sont présentes.
 */
export const MOTIFS_TIERS = [
	['tiers_identifiant_type_inconnu', 422],
	['tiers_compte_bancaire_type_inconnu', 422],
	['tiers_valeur_invalide', 422],
	['tiers_caractere_invalide', 422],
	['tiers_trop_d_identifiants', 422],
	['tiers_trop_d_adresses', 422],
	['tiers_trop_de_contacts', 422],
	['tiers_trop_de_comptes_bancaires', 422],
	['tiers_code_deja_utilise', 409],
	['tiers_code_tirage_impossible', 409],
	['fusion_chainee', 409],
	['fusion_non_rompable', 409],
	['tiers_non_archive', 409],
	['tiers_solde_non_nul', 409],
	['tiers_echeance_ouverte', 409],
	['tiers_brouillon_en_cours', 409],
	['anonymisation_delai_non_ecoule', 409],
	['aucun_changement', 409]
] as const;
