// Lectures du référentiel du dossier utiles à la saisie : comptes, journaux, tiers, exercices.
// Simple affichage et aide à la frappe : le serveur contrôle seul les comptes et tiers admis.

import type { ClientApi } from './client.ts';
import { chaineFacultative, chaines, curseurOuNul, estId, estObjet, tableauDe } from './gardes.ts';
import type { Garde, Uuid } from './types.ts';

export interface Compte {
	id: Uuid;
	numero: string;
	intitule: string;
	actif: boolean;
	/** Compte de mouvement (sans enfant) : seul un tel compte reçoit des écritures. */
	mouvement: boolean;
	/** Compte collectif de tiers (la fiche d'un tiers en choisit un) ; absent si le serveur l'omet. */
	collectif?: boolean;
	/**
	 * Lettrage admis sur ce compte (le prédicat même des routes du lettrage, données `syscohada` :
	 * Tryton `account/account.py:498`, Odoo `account/models/account_account.py:89`, drapeau
	 * `reconcile`). L'interface ne devine plus aucun numéro de compte.
	 */
	lettrable: boolean;
	/**
	 * Types de tiers admis sur un compte **collectif** (marque `tiers` du référentiel du dossier,
	 * dans l'ordre du serveur) ; vide pour un compte non collectif ou sans marque.
	 */
	types_tiers: string[];
}

export interface Journal {
	id: Uuid;
	code: string;
	intitule: string;
}

export interface Tiers {
	id: Uuid;
	nom: string;
	actif: boolean;
	/** Code auxiliaire (unique, immuable), rendu par la liste de l'API. */
	code?: string;
}

export interface Periode {
	id: Uuid;
	debut: string;
	fin: string;
	statut: string;
}

export interface Exercice {
	id: Uuid;
	code: string;
	debut: string;
	fin: string;
	statut: string;
	periodes: Periode[];
}

const estCompte = (v: unknown): v is Compte =>
	estObjet(v) &&
	estId(v.id) &&
	chaines(v, ['numero', 'intitule']) &&
	typeof v.actif === 'boolean' &&
	typeof v.mouvement === 'boolean' &&
	(v.collectif === undefined || typeof v.collectif === 'boolean') &&
	typeof v.lettrable === 'boolean' &&
	tableauDe(
		v.types_tiers,
		(t): t is string => typeof t === 'string' && /^[a-z0-9_]{1,64}$/.test(t)
	);

const estJournal = (v: unknown): v is Journal =>
	estObjet(v) && estId(v.id) && chaines(v, ['code', 'intitule']);

const estTiers = (v: unknown): v is Tiers =>
	estObjet(v) &&
	estId(v.id) &&
	typeof v.nom === 'string' &&
	typeof v.actif === 'boolean' &&
	chaineFacultative(v, 'code');

const estPeriode = (v: unknown): v is Periode =>
	estObjet(v) && estId(v.id) && chaines(v, ['debut', 'fin', 'statut']);

const estExercice = (v: unknown): v is Exercice =>
	estObjet(v) &&
	estId(v.id) &&
	chaines(v, ['code', 'debut', 'fin', 'statut']) &&
	tableauDe(v.periodes, estPeriode);

function liste<T, K extends string>(cle: K, garde: (v: unknown) => v is T): Garde<Record<K, T[]>> {
	return (v): v is Record<K, T[]> => estObjet(v) && tableauDe(v[cle], garde);
}

const base = (cabinet: Uuid, dossier: Uuid) => `/api/cabinets/${cabinet}/dossiers/${dossier}`;

export async function listerComptes(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid
): Promise<Compte[]> {
	return (await api.lire(`${base(cabinet, dossier)}/comptes`, liste('comptes', estCompte))).comptes;
}

export async function listerJournaux(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid
): Promise<Journal[]> {
	return (await api.lire(`${base(cabinet, dossier)}/journaux`, liste('journaux', estJournal)))
		.journaux;
}

export async function listerExercices(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid
): Promise<Exercice[]> {
	return (await api.lire(`${base(cabinet, dossier)}/exercices`, liste('exercices', estExercice)))
		.exercices;
}

const estPageTiers: Garde<{ tiers: Tiers[]; suite?: string | null }> = (
	v
): v is { tiers: Tiers[]; suite?: string | null } =>
	estObjet(v) && tableauDe(v.tiers, estTiers) && curseurOuNul(v.suite);

/** Pages lues au plus par {@link listerTiersBorne} (200 tiers par page). */
export const PAGES_TIERS_MAX = 20;

/**
 * Tiers du dossier, page par page (200 par page, au plus {@link PAGES_TIERS_MAX} pages) ;
 * `tronquee` est vrai si le serveur annonçait encore une page : des tiers manquent alors à la liste.
 */
export async function listerTiersBorne(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid
): Promise<{ tiers: Tiers[]; tronquee: boolean }> {
	const tous: Tiers[] = [];
	let apres: string | null = null;
	for (let page = 0; page < PAGES_TIERS_MAX; page += 1) {
		const suffixe: string = apres === null ? '' : `&apres=${encodeURIComponent(apres)}`;
		const lue = await api.lire(
			`${base(cabinet, dossier)}/tiers?limite=200${suffixe}`,
			estPageTiers
		);
		tous.push(...lue.tiers);
		if (lue.suite === null || lue.suite === undefined) return { tiers: tous, tronquee: false };
		apres = lue.suite;
	}
	return { tiers: tous, tronquee: true };
}

/** Tous les tiers du dossier (au plus 20 pages de 200 ; voir {@link listerTiersBorne} pour le savoir). */
export async function listerTiers(api: ClientApi, cabinet: Uuid, dossier: Uuid): Promise<Tiers[]> {
	return (await listerTiersBorne(api, cabinet, dossier)).tiers;
}
