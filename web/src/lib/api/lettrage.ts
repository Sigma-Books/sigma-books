// Lettrage manuel : types, gardes, corps et appels des routes
// `…/dossiers/{dossier}/lettrage/…` (`crates/api/src/serveur/routes/lettrage.rs`, ADR 0032).
//
// Le serveur décide de tout : conditions du lettrage (même compte lettrable, même tiers, lignes
// validées, résiduels), imputation des montants, lettre, date de l'opération, refus après clôture
// du dé-lettrage. L'interface met en forme la demande et affiche la réponse : les montants restent
// des chaînes décimales exactes (jamais de `number`).

import { estDateIso } from '../dates.ts';
import { lireCanonique } from '../montants.ts';
import type { ClientApi } from './client.ts';
import { curseurOuNul, entier, estId, estObjet, tableauDe } from './gardes.ts';
import { lireUuid, type Garde, type Uuid } from './types.ts';

/** Sens d'une ligne : le serveur n'en connaît que deux. */
export type SensLigne = 'debit' | 'credit';

/** Ligne citée par un lettrage ou un lien : écriture validée et position (à partir de 1). */
export interface RefLigne {
	ecriture: Uuid;
	position: number;
}

export interface LigneLettrable {
	ecriture: Uuid;
	/** Numéro de l'écriture (`OD-2026-000001`), texte d'affichage du serveur. */
	numero: string;
	position: number;
	date: string;
	sens: SensLigne;
	/** Montant de la ligne, décimal canonique. */
	montant: string;
	/** Résiduel calculé par le serveur : montant moins les liens non rompus. */
	residuel: string;
	/** Lettres des lettrages non rompus qui citent la ligne. */
	lettres: string[];
	tiers: Uuid | null;
}

/**
 * Ligne d'une **lecture** (par tiers ou par compte) : la ligne, plus le libellé de son écriture et
 * son échéance effective au jour du dossier, comme les listes de lignes à lettrer de Tryton
 * (`account/view/move_line_list_reconcile.xml:8-10` : libellé, `maturity_date`) et d'Odoo
 * (`account/views/account_move_views.xml:188`, `date_maturity`). Les réponses d'un lettrage et d'une
 * rupture, elles, n'ont ni l'un ni l'autre.
 */
export interface LigneLue extends LigneLettrable {
	/** Libellé de l'écriture validée (la ligne n'a pas de libellé propre) ; texte libre à afficher en `<bdi>`. */
	libelle: string;
	/** Échéance effective (initiale, puis révisions) d'une ligne de tiers ; `null` sans tiers. */
	echeance: string | null;
}

export interface LienLettrage {
	debit: RefLigne;
	credit: RefLigne;
	montant: string;
}

export interface RuptureLettrage {
	id: Uuid;
	date: string;
	auteur: Uuid;
	motif: string;
}

export type OrigineLettrage = 'manuelle' | 'automatique' | 'proposition_validee';

export interface Lettrage {
	id: Uuid;
	lettre: string;
	date: string;
	origine: OrigineLettrage;
	auteur: Uuid | null;
	/** Non rompu, toutes ses lignes soldées (calculé par le serveur). */
	total: boolean;
	date_effet: string | null;
	rupture: RuptureLettrage | null;
	liens: LienLettrage[];
}

export interface CompteLettrage {
	compte: { id: Uuid; numero: string };
	lignes: LigneLue[];
	lettrages: Lettrage[];
}

/** `GET …/lettrage/tiers/{tiers}` et `GET …/lettrage/comptes/{compte}`. */
export interface LectureLettrage {
	id: Uuid;
	comptes: CompteLettrage[];
	/** Curseur de la page suivante (`apres`), absent sur la dernière. */
	suivant: string | null;
}

/** Réponse de `POST …/lettrage/lettrages` (201). */
export interface LettrageCree {
	id: Uuid;
	compte: { id: Uuid; numero: string };
	lettre: string;
	date: string;
	origine: OrigineLettrage;
	total: boolean;
	liens: LienLettrage[];
	/** Lignes lettrées, avec leur résiduel après le lettrage. */
	lignes: LigneLettrable[];
	/** Avertissements (jamais des refus), par code stable. */
	avertissements: string[];
}

/** Réponse de `POST …/lettrage/lettrages/{lettrage}/rupture` (201). */
export interface RuptureCreee {
	id: Uuid;
	lettrage: Uuid;
	compte: { id: Uuid; numero: string };
	lettre: string;
	date: string;
	/** Lignes du lettrage rompu, avec le résiduel rétabli. */
	lignes: LigneLettrable[];
}

/** Longueur maximale d'un motif de rupture, en octets (le serveur refuse au-delà). */
export const MOTIF_RUPTURE_OCTETS_MAX = 400;

/** Avertissement du lettrage : l'exercice de l'opération est déjà clos, le dé-lettrage sera refusé. */
export const AVERTISSEMENT_NON_ROMPABLE = 'lettrage_non_rompable';

// --- Gardes -----------------------------------------------------------------------------------

const estDate = (v: unknown): v is string => typeof v === 'string' && estDateIso(v);
const estTexte = (v: unknown): v is string => typeof v === 'string' && v.length <= 2000;
const estIdNul = (v: unknown): v is Uuid | null => v === null || estId(v);

/** Montant ou résiduel : décimal canonique, sans signe (le sens porte le signe). */
export const estMontantCanonique = (v: unknown): v is string =>
	typeof v === 'string' && lireCanonique(v) === v;

const estSens = (v: unknown): v is SensLigne => v === 'debit' || v === 'credit';
const estOrigine = (v: unknown): v is OrigineLettrage =>
	v === 'manuelle' || v === 'automatique' || v === 'proposition_validee';
const estPosition = (v: unknown): v is number => entier(v) && v >= 1;

function estRefLigne(v: unknown): v is RefLigne {
	return estObjet(v) && estId(v.ecriture) && estPosition(v.position);
}

function estReferenceCompte(v: unknown): v is { id: Uuid; numero: string } {
	return estObjet(v) && estId(v.id) && estTexte(v.numero) && v.numero !== '';
}

export function estLigneLettrable(v: unknown): v is LigneLettrable {
	return (
		estObjet(v) &&
		estId(v.ecriture) &&
		estTexte(v.numero) &&
		estPosition(v.position) &&
		estDate(v.date) &&
		estSens(v.sens) &&
		estMontantCanonique(v.montant) &&
		estMontantCanonique(v.residuel) &&
		tableauDe(v.lettres, estTexte) &&
		estIdNul(v.tiers)
	);
}

export function estLigneLue(v: unknown): v is LigneLue {
	if (!estLigneLettrable(v)) return false;
	const o = v as LigneLettrable & { libelle?: unknown; echeance?: unknown };
	return estTexte(o.libelle) && (o.echeance === null || estDate(o.echeance));
}

function estLien(v: unknown): v is LienLettrage {
	return (
		estObjet(v) && estRefLigne(v.debit) && estRefLigne(v.credit) && estMontantCanonique(v.montant)
	);
}

function estRupture(v: unknown): v is RuptureLettrage {
	return estObjet(v) && estId(v.id) && estDate(v.date) && estId(v.auteur) && estTexte(v.motif);
}

export function estLettrage(v: unknown): v is Lettrage {
	return (
		estObjet(v) &&
		estId(v.id) &&
		estTexte(v.lettre) &&
		v.lettre !== '' &&
		estDate(v.date) &&
		estOrigine(v.origine) &&
		estIdNul(v.auteur ?? null) &&
		typeof v.total === 'boolean' &&
		(v.date_effet === null || v.date_effet === undefined || estDate(v.date_effet)) &&
		(v.rupture === null || v.rupture === undefined || estRupture(v.rupture)) &&
		tableauDe(v.liens, estLien)
	);
}

function estCompteLettrage(v: unknown): v is CompteLettrage {
	return (
		estObjet(v) &&
		estReferenceCompte(v.compte) &&
		tableauDe(v.lignes, estLigneLue) &&
		tableauDe(v.lettrages, estLettrage)
	);
}

export const estLectureLettrage: Garde<LectureLettrage> = (v): v is LectureLettrage =>
	estObjet(v) && estId(v.id) && tableauDe(v.comptes, estCompteLettrage) && curseurOuNul(v.suivant);

const estCodeAvertissement = (v: unknown): v is string =>
	typeof v === 'string' && /^[a-z0-9_]{1,64}$/.test(v);

export const estLettrageCree: Garde<LettrageCree> = (v): v is LettrageCree =>
	estObjet(v) &&
	estId(v.id) &&
	estReferenceCompte(v.compte) &&
	estTexte(v.lettre) &&
	estDate(v.date) &&
	estOrigine(v.origine) &&
	typeof v.total === 'boolean' &&
	tableauDe(v.liens, estLien) &&
	tableauDe(v.lignes, estLigneLettrable) &&
	tableauDe(v.avertissements, estCodeAvertissement);

export const estRuptureCreee: Garde<RuptureCreee> = (v): v is RuptureCreee =>
	estObjet(v) &&
	estId(v.id) &&
	estId(v.lettrage) &&
	estReferenceCompte(v.compte) &&
	estTexte(v.lettre) &&
	estDate(v.date) &&
	tableauDe(v.lignes, estLigneLettrable);

// --- Corps ------------------------------------------------------------------------------------

/** Corps de `POST …/lettrage/lettrages` : les lignes à lettrer ensemble, un seul appel. */
export interface CorpsLettrage {
	lignes: { ecriture: string; position: number }[];
}

export function corpsLettrage(lignes: readonly RefLigne[]): CorpsLettrage {
	return { lignes: lignes.map((l) => ({ ecriture: l.ecriture, position: l.position })) };
}

/** Corps de `POST …/rupture` : le motif seul (le serveur en refuse un vide ou trop long). */
export function corpsRupture(motif: string): { motif: string } {
	return { motif: motif.trim() };
}

// --- Appels -----------------------------------------------------------------------------------

const base = (cabinet: Uuid, dossier: Uuid) =>
	`/api/cabinets/${cabinet}/dossiers/${dossier}/lettrage`;

/** Page demandée : curseur du serveur (`suivant` de la page précédente) et taille. */
export interface PageLettrage {
	apres?: string;
	limite?: number;
	/**
	 * `true` : seulement les lignes de résiduel non nul, filtrées **par le serveur** (Odoo
	 * `account_move_views.xml:348`, « With residual »). Absent ou `false` : toutes les lignes.
	 */
	ouvertes?: boolean;
}

const CURSEUR = /^[0-9]{1,19}-[0-9]{1,5}$/;

/** Paramètres de pagination ; un curseur de forme inattendue n'est jamais recopié dans l'adresse. */
export function parametresPage(page: PageLettrage): string {
	const paires: string[] = [];
	if (page.limite !== undefined) {
		if (!Number.isSafeInteger(page.limite) || page.limite < 1) throw new TypeError('limite');
		paires.push(`limite=${page.limite}`);
	}
	if (page.apres !== undefined) {
		if (!CURSEUR.test(page.apres)) throw new TypeError('curseur');
		paires.push(`apres=${page.apres}`);
	}
	if (page.ouvertes === true) paires.push('ouvertes=true');
	return paires.length === 0 ? '' : `?${paires.join('&')}`;
}

function identifiant(valeur: string): Uuid {
	const id = lireUuid(valeur);
	if (id === null) throw new TypeError('identifiant invalide');
	return id;
}

/** Lignes lettrables d'un tiers (résiduels, lettres, lettrages et ruptures), page par page. */
export function lireLettrageTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	tiers: string,
	page: PageLettrage = {}
): Promise<LectureLettrage> {
	return api.lire(
		`${base(cabinet, dossier)}/tiers/${identifiant(tiers)}${parametresPage(page)}`,
		estLectureLettrage
	);
}

/** Lignes d'un compte lettrable (compte d'attente…), page par page. */
export function lireLettrageCompte(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	page: PageLettrage = {}
): Promise<LectureLettrage> {
	return api.lire(
		`${base(cabinet, dossier)}/comptes/${identifiant(compte)}${parametresPage(page)}`,
		estLectureLettrage
	);
}

/** Lettre N lignes d'un même compte en un appel (partiel admis : le serveur impute). */
export function lettrer(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	lignes: readonly RefLigne[]
): Promise<LettrageCree> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/lettrages`,
		estLettrageCree,
		corpsLettrage(lignes)
	);
}

/** Dé-lettrage : ajoute une rupture (jamais une suppression), avec son motif. */
export function rompre(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	lettrage: string,
	motif: string
): Promise<RuptureCreee> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/lettrages/${identifiant(lettrage)}/rupture`,
		estRuptureCreee,
		corpsRupture(motif)
	);
}

/**
 * Motifs de refus du lettrage et du dé-lettrage, avec leur statut (`routes/lettrage.rs`,
 * `erreur.rs`). Chacun a son message (`saisie.motif.<motif>`) ; les tests le vérifient.
 */
export const MOTIFS_LETTRAGE = [
	['lettrage_ligne_inconnue', 422],
	['lettrage_comptes_differents', 422],
	['lettrage_compte_non_lettrable', 422],
	['lettrage_ligne_en_double', 422],
	['lettrage_sens_manquant', 422],
	['lettrage_tiers_differents', 422],
	['lettrage_devise_etrangere', 422],
	['lettrage_motif_invalide', 422],
	['lettrage_trop_de_lignes', 422],
	['lettrage_ligne_soldee', 409],
	['lettrage_exercice_clos', 409],
	['lettrage_deja_rompu', 409]
] as const;

/** Code d'un refus 409 : l'exercice du lettrage est clos, le dé-lettrage est refusé (ADR 0032, B2). */
export const MOTIF_EXERCICE_CLOS = 'lettrage_exercice_clos';
