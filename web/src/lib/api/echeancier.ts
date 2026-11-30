// Échéancier : conditions de règlement, assistant d'échéances, échéances des lignes validées et
// révisions (`crates/api/src/serveur/routes/echeancier.rs`, ADR 0033). Types, gardes, corps, appels.
//
// Le serveur calcule tout : termes d'une condition appliquée à une date et un montant, échéance
// effective, résiduel, statut et situation (échue, à échoir, soldée), retard en jours. L'interface
// met en forme la demande et affiche la réponse ; aucun terme ni statut n'est calculé ici. Les
// montants restent des chaînes décimales exactes.

import { estDateIso } from '../dates.ts';
import type { ClientApi } from './client.ts';
import { curseurOuNul, entier, estId, estObjet, tableauDe } from './gardes.ts';
import { estMontantCanonique } from './lettrage.ts';
import { lireUuid, type Garde, type Uuid } from './types.ts';

/** Nature de la valeur d'un terme : part du total, montant fixe, ou solde. */
export type ValeurTerme = 'pourcentage' | 'fixe' | 'solde';
export const VALEURS_TERME: readonly ValeurTerme[] = ['pourcentage', 'fixe', 'solde'];

/** Point de départ du délai d'un terme (liste fermée du serveur). */
export type DelaiTerme = 'jours' | 'fin_de_mois' | 'fin_du_mois_suivant' | 'jour_du_mois_suivant';
export const DELAIS_TERME: readonly DelaiTerme[] = [
	'jours',
	'fin_de_mois',
	'fin_du_mois_suivant',
	'jour_du_mois_suivant'
];

export interface Terme {
	valeur: ValeurTerme;
	/** Pourcentage du total ou montant fixe (décimal canonique) ; absent pour le solde. */
	montant?: string;
	delai: DelaiTerme;
	jours: number;
	/** Jour du mois suivant (0 : fin du mois), pour `jour_du_mois_suivant` seulement. */
	jour?: number;
}

export interface Condition {
	id: Uuid;
	code: string;
	libelle: string;
	actif: boolean;
	termes: Terme[];
}

export interface TermeCalcule {
	date: string;
	montant: string;
}

/** Termes calculés par le serveur pour une date et un montant, sans rien écrire. */
export interface CalculEcheances {
	id: Uuid;
	date: string;
	montant: string;
	termes: TermeCalcule[];
}

export type StatutReglement = 'ouverte' | 'partiellement_reglee' | 'soldee';
export type Situation = 'a_echoir' | 'echue' | 'soldee';

export interface RevisionEcheance {
	rang: number;
	nouvelle_echeance: string;
	date_operation: string;
	motif: string;
	auteur: Uuid;
	cree_le: string;
}

export interface LigneEcheance {
	position: number;
	compte: string;
	tiers: Uuid;
	sens: 'debit' | 'credit';
	montant: string;
	/** Échéance copiée à la validation ; absente : repli sur la date comptable. */
	echeance_initiale: string | null;
	/** Échéance effective à la date `au`. */
	echeance: string;
	residuel: string;
	statut: StatutReglement;
	situation: Situation;
	/** Retard en jours d'une échéance échue. */
	retard_jours: number | null;
	revisions: RevisionEcheance[];
}

export interface EcheancesEcriture {
	/** Écriture validée. */
	id: Uuid;
	date_comptable: string;
	au: string;
	lignes: LigneEcheance[];
}

/**
 * Ligne de l'échéancier d'un tiers : son écriture (identifiant, numéro, date comptable, libellé),
 * puis la ligne comme dans l'échéancier d'une écriture. Le libellé est un texte libre à afficher en
 * `<bdi>`.
 */
export interface LigneEcheanceTiers extends LigneEcheance {
	ecriture: Uuid;
	numero: string;
	date_comptable: string;
	libelle: string;
}

/** Réponse de `GET …/echeances/tiers/{tiers}` : une page, dans l'ordre de la chaîne. */
export interface EcheancesTiers {
	/** Tiers lu. */
	id: Uuid;
	au: string;
	lignes: LigneEcheanceTiers[];
	/** Curseur de la page suivante (`apres`), absent sur la dernière page. */
	suivant: string | null;
}

// --- Gardes -----------------------------------------------------------------------------------

const estDate = (v: unknown): v is string => typeof v === 'string' && estDateIso(v);
const estTexte = (v: unknown): v is string => typeof v === 'string' && v.length <= 2000;

function estTerme(v: unknown): v is Terme {
	return (
		estObjet(v) &&
		(VALEURS_TERME as readonly unknown[]).includes(v.valeur) &&
		(v.montant === undefined || estMontantCanonique(v.montant)) &&
		(DELAIS_TERME as readonly unknown[]).includes(v.delai) &&
		entier(v.jours) &&
		(v.jour === undefined || (entier(v.jour) && v.jour >= 0 && v.jour <= 31))
	);
}

export function estCondition(v: unknown): v is Condition {
	return (
		estObjet(v) &&
		estId(v.id) &&
		estTexte(v.code) &&
		estTexte(v.libelle) &&
		typeof v.actif === 'boolean' &&
		tableauDe(v.termes, estTerme)
	);
}

export const estListeConditions: Garde<{ conditions: Condition[] }> = (
	v
): v is { conditions: Condition[] } => estObjet(v) && tableauDe(v.conditions, estCondition);

export const estCalcul: Garde<CalculEcheances> = (v): v is CalculEcheances =>
	estObjet(v) &&
	estId(v.id) &&
	estDate(v.date) &&
	estMontantCanonique(v.montant) &&
	tableauDe(
		v.termes,
		(t): t is TermeCalcule => estObjet(t) && estDate(t.date) && estMontantCanonique(t.montant)
	);

function estRevision(v: unknown): v is RevisionEcheance {
	return (
		estObjet(v) &&
		entier(v.rang) &&
		estDate(v.nouvelle_echeance) &&
		estDate(v.date_operation) &&
		estTexte(v.motif) &&
		estId(v.auteur) &&
		estTexte(v.cree_le)
	);
}

const STATUTS: readonly unknown[] = ['ouverte', 'partiellement_reglee', 'soldee'];
const SITUATIONS: readonly unknown[] = ['a_echoir', 'echue', 'soldee'];

function estLigneEcheance(v: unknown): v is LigneEcheance {
	return (
		estObjet(v) &&
		entier(v.position) &&
		v.position >= 1 &&
		estTexte(v.compte) &&
		estId(v.tiers) &&
		(v.sens === 'debit' || v.sens === 'credit') &&
		estMontantCanonique(v.montant) &&
		(v.echeance_initiale === null ||
			v.echeance_initiale === undefined ||
			estDate(v.echeance_initiale)) &&
		estDate(v.echeance) &&
		estMontantCanonique(v.residuel) &&
		STATUTS.includes(v.statut) &&
		SITUATIONS.includes(v.situation) &&
		(v.retard_jours === undefined || v.retard_jours === null || entier(v.retard_jours)) &&
		tableauDe(v.revisions, estRevision)
	);
}

function estLigneEcheanceTiers(v: unknown): v is LigneEcheanceTiers {
	if (!estLigneEcheance(v)) return false;
	const o = v as LigneEcheance & Record<string, unknown>;
	return (
		estId(o.ecriture) && estTexte(o.numero) && estDate(o.date_comptable) && estTexte(o.libelle)
	);
}

export const estEcheancesTiers: Garde<EcheancesTiers> = (v): v is EcheancesTiers => {
	if (
		!estObjet(v) ||
		!estId(v.id) ||
		!estDate(v.au) ||
		!tableauDe(v.lignes, estLigneEcheanceTiers) ||
		!curseurOuNul(v.suivant)
	) {
		return false;
	}
	// Absent, `null` : dernière page.
	v.suivant = v.suivant ?? null;
	return true;
};

export const estEcheancesEcriture: Garde<EcheancesEcriture> = (v): v is EcheancesEcriture =>
	estObjet(v) &&
	estId(v.id) &&
	estDate(v.date_comptable) &&
	estDate(v.au) &&
	tableauDe(v.lignes, estLigneEcheance);

// --- Corps ------------------------------------------------------------------------------------

/** Corps de `POST …/conditions-reglement`. */
export interface CorpsCondition {
	code: string;
	libelle: string;
	termes: Terme[];
}

/** Corps de `POST …/conditions-reglement/{condition}/modification` : au moins un champ. */
export interface CorpsModificationCondition {
	libelle?: string;
	actif?: boolean;
	termes?: Terme[];
}

/** Corps de `POST …/echeances/{ecriture}/revisions`. */
export interface CorpsRevision {
	position: number;
	nouvelle_echeance: string;
	motif: string;
}

/** Longueur maximale d'un motif de révision, en octets (le serveur refuse au-delà). */
export const MOTIF_REVISION_OCTETS_MAX = 400;

export function corpsRevision(position: number, nouvelle: string, motif: string): CorpsRevision {
	return { position, nouvelle_echeance: nouvelle, motif: motif.trim() };
}

// --- Appels -----------------------------------------------------------------------------------

const base = (cabinet: Uuid, dossier: Uuid) => `/api/cabinets/${cabinet}/dossiers/${dossier}`;

function identifiant(valeur: string): Uuid {
	const id = lireUuid(valeur);
	if (id === null) throw new TypeError('identifiant invalide');
	return id;
}

export async function listerConditions(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid
): Promise<Condition[]> {
	return (await api.lire(`${base(cabinet, dossier)}/conditions-reglement`, estListeConditions))
		.conditions;
}

export function creerCondition(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	corps: CorpsCondition
): Promise<Condition> {
	return api.muter('POST', `${base(cabinet, dossier)}/conditions-reglement`, estCondition, corps);
}

export function modifierCondition(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	condition: string,
	corps: CorpsModificationCondition
): Promise<Condition> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/conditions-reglement/${identifiant(condition)}/modification`,
		estCondition,
		corps
	);
}

/**
 * Assistant à la saisie : le serveur calcule les termes de la condition pour une date `AAAA-MM-JJ`
 * et un montant canonique ; rien n'est écrit. Date et montant sont vérifiés avant de former
 * l'adresse.
 */
export function calculerEcheances(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	condition: string,
	date: string,
	montant: string
): Promise<CalculEcheances> {
	if (!estDateIso(date)) throw new TypeError('date invalide');
	if (!estMontantCanonique(montant)) throw new TypeError('montant invalide');
	return api.lire(
		`${base(cabinet, dossier)}/conditions-reglement/${identifiant(condition)}/echeances?date=${date}&montant=${montant}`,
		estCalcul
	);
}

/** Échéances des lignes de tiers d'une écriture validée, statut et situation calculés. */
export function lireEcheances(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	ecriture: string,
	au?: string
): Promise<EcheancesEcriture> {
	if (au !== undefined && !estDateIso(au)) throw new TypeError('date invalide');
	const suite = au === undefined ? '' : `?au=${au}`;
	return api.lire(
		`${base(cabinet, dossier)}/echeances/${identifiant(ecriture)}${suite}`,
		estEcheancesEcriture
	);
}

/** Lignes par page de l'échéancier d'un tiers : défaut du serveur (`ECHEANCES_LUES_DEFAUT`), au plus 1 000. */
export const ECHEANCES_PAR_PAGE = 200;
const ECHEANCES_LUES_MAX = 1_000;
const CURSEUR = /^[0-9]{1,19}-[0-9]{1,5}$/;

/** Page demandée de l'échéancier d'un tiers. */
export interface PageEcheances {
	/** Curseur rendu par la page précédente (`suivant`). */
	apres?: string;
	limite?: number;
	/** `true` : seulement les lignes de résiduel non nul, filtrées par le serveur. */
	ouvertes?: boolean;
	/** Date de calcul des situations `AAAA-MM-JJ` ; absente : le jour du dossier. */
	au?: string;
}

/** Paramètres de la requête, vérifiés avant de former l'adresse (un curseur inattendu n'est jamais recopié). */
export function parametresEcheances(page: PageEcheances): string {
	const paires: string[] = [];
	if (page.au !== undefined) {
		if (!estDateIso(page.au)) throw new TypeError('date invalide');
		paires.push(`au=${page.au}`);
	}
	if (page.ouvertes === true) paires.push('ouvertes=true');
	if (page.limite !== undefined) {
		if (!Number.isSafeInteger(page.limite) || page.limite < 1 || page.limite > ECHEANCES_LUES_MAX) {
			throw new TypeError('limite');
		}
		paires.push(`limite=${page.limite}`);
	}
	if (page.apres !== undefined) {
		if (!CURSEUR.test(page.apres)) throw new TypeError('curseur');
		paires.push(`apres=${page.apres}`);
	}
	return paires.length === 0 ? '' : `?${paires.join('&')}`;
}

/**
 * Échéances des lignes d'un tiers **et des sources de ses fusions non rompues**, page par page
 * (statut, situation et retard calculés par le serveur). Remplace la lecture écriture par écriture.
 */
export function lireEcheancesTiers(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	tiers: string,
	page: PageEcheances = {}
): Promise<EcheancesTiers> {
	return api.lire(
		`${base(cabinet, dossier)}/echeances/tiers/${identifiant(tiers)}${parametresEcheances(page)}`,
		estEcheancesTiers
	);
}

/** Révision d'une échéance (ajout seul, motif obligatoire) ; rend la ligne après révision. */
export function reviserEcheance(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	ecriture: string,
	corps: CorpsRevision
): Promise<EcheancesEcriture> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/echeances/${identifiant(ecriture)}/revisions`,
		estEcheancesEcriture,
		corps
	);
}

/**
 * Motifs de refus de l'échéancier et leur statut (`routes/echeancier.rs`, `erreur.rs`). Chacun a
 * son message (`saisie.motif.<motif>`) ; les tests le vérifient.
 */
export const MOTIFS_ECHEANCIER = [
	['condition_reglement_invalide', 422],
	['echeance_motif_invalide', 422],
	['echeance_sans_tiers', 422],
	['condition_reglement_code_deja_utilise', 409],
	['echeance_soldee', 409],
	['echeance_revision_concurrente', 409],
	['aucun_changement', 409]
] as const;

/** Code du 409 d'une révision concurrente : l'interface relit les échéances avant de réessayer. */
export const MOTIF_REVISION_CONCURRENTE = 'echeance_revision_concurrente';
