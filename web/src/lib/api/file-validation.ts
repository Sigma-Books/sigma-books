// File de validation du cabinet (L4, PR 16b ; `crates/api/src/serveur/routes/brouillard/file.rs`),
// pages rasterisées d'une pièce (`routes/pieces/images.rs`) et doublons proposés
// (`routes/pieces/doublons.rs`) : types, gardes et appels.
//
// Tout ce que le serveur rend d'un document ou du modèle (libellé, raisons, alertes, motifs) est une
// donnée **non fiable** : l'interface ne l'affiche que comme du texte. Les codes (niveau, raisons,
// alertes, motifs) sont stables ; leurs libellés sont ceux de `i18n/` (jamais ceux du serveur).

import type { ClientApi } from './client.ts';
import { chaines, curseurOuNul, entier, estId, estObjet, tableauDe } from './gardes.ts';
import { estPiece, type Piece } from './pieces.ts';
import type { Garde, Uuid } from './types.ts';

/** Une proposition de l'IA au brouillard, avec son niveau de confiance et son éligibilité au lot. */
export interface Proposition {
	brouillon: Uuid;
	/** Version à citer pour valider (verrou optimiste). */
	version: number;
	journal: string;
	date: string;
	libelle: string;
	/** Total des débits, décimal exact en texte (devise de tenue du dossier). */
	total_debit: string;
	a_revoir: boolean;
	niveau: string | null;
	raisons: string[];
	alertes: string[];
	origine_imputation: string | null;
	piece: Uuid | null;
	etat_piece: string | null;
	tiers: Uuid | null;
	doublons_en_attente: number;
	eligible_lot: boolean;
	motifs_ineligibilite: string[];
}

/** Limites d'instance rendues avec la file (L4 PR 16a-5) : jamais de valeur codée en dur ici. */
export interface Limites {
	/** Plafond d'un lot des « élevés » (`SIGMA_LOT_ELEVES_MAX`, 1 à 100). */
	lot_eleves_max: number;
}

export interface PageFile {
	propositions: Proposition[];
	limites: Limites;
	/** Curseur de la page suivante ; absent ou nul en fin de liste. */
	suivant?: string | null;
}

const texteOuNul = (v: unknown): v is string | null => v === null || typeof v === 'string';
const idOuNul = (v: unknown): v is Uuid | null => v === null || estId(v);
const codes = (v: unknown): v is string[] =>
	Array.isArray(v) && v.every((c) => typeof c === 'string' && /^[a-z0-9_]{1,64}$/.test(c));

export const estProposition: Garde<Proposition> = (v): v is Proposition =>
	estObjet(v) &&
	estId(v.brouillon) &&
	entier(v.version) &&
	chaines(v, ['journal', 'date', 'libelle', 'total_debit']) &&
	typeof v.a_revoir === 'boolean' &&
	texteOuNul(v.niveau) &&
	codes(v.raisons) &&
	codes(v.alertes) &&
	texteOuNul(v.origine_imputation) &&
	idOuNul(v.piece) &&
	texteOuNul(v.etat_piece) &&
	idOuNul(v.tiers) &&
	entier(v.doublons_en_attente) &&
	typeof v.eligible_lot === 'boolean' &&
	codes(v.motifs_ineligibilite);

const estLimites = (v: unknown): v is Limites =>
	estObjet(v) && entier(v.lot_eleves_max) && v.lot_eleves_max >= 1 && v.lot_eleves_max <= 100;

export const estPageFile: Garde<PageFile> = (v): v is PageFile =>
	estObjet(v) &&
	tableauDe(v.propositions, estProposition) &&
	estLimites(v.limites) &&
	curseurOuNul(v.suivant);

/** Une page rasterisée d'une pièce (dimensions en pixels, taille en octets). */
export interface PageImage {
	page: number;
	largeur: number;
	hauteur: number;
	taille: number;
}

export const estPagesImages: Garde<{ pages: PageImage[] }> = (v): v is { pages: PageImage[] } =>
	estObjet(v) &&
	tableauDe(
		v.pages,
		(p): p is PageImage =>
			estObjet(p) &&
			entier(p.page) &&
			p.page >= 1 &&
			entier(p.largeur) &&
			entier(p.hauteur) &&
			entier(p.taille)
	);

/** Décision déjà prise sur une paire de pièces. */
export interface DecisionDoublon {
	decision: string;
	piece_conservee: Uuid | null;
	decide_par: Uuid;
	decide_le: string;
}

/** Proposition de doublon vue de la pièce demandée (`autre` est l'autre pièce de la paire). */
export interface Doublon {
	autre: Uuid;
	couche: number;
	motif: string;
	/** `fusion` ou `lien` : ce que l'IA propose. */
	proposition: string;
	cree_le: string;
	decision: DecisionDoublon | null;
}

const estDecision = (v: unknown): v is DecisionDoublon =>
	estObjet(v) &&
	typeof v.decision === 'string' &&
	idOuNul(v.piece_conservee) &&
	estId(v.decide_par) &&
	typeof v.decide_le === 'string';

export const estDoublon: Garde<Doublon> = (v): v is Doublon =>
	estObjet(v) &&
	estId(v.autre) &&
	entier(v.couche) &&
	v.couche >= 1 &&
	v.couche <= 4 &&
	typeof v.motif === 'string' &&
	typeof v.proposition === 'string' &&
	typeof v.cree_le === 'string' &&
	(v.decision === null || estDecision(v.decision));

export const estListeDoublons: Garde<Doublon[]> = (v): v is Doublon[] => tableauDe(v, estDoublon);

/** Résultat d'une décision (la pièce, la paire et l'effet sur les brouillons). */
export interface ResultatDecision {
	decision: string;
	piece_conservee: Uuid | null;
	effet: string;
}

export const estResultatDecision: Garde<ResultatDecision> = (v): v is ResultatDecision =>
	estObjet(v) &&
	typeof v.decision === 'string' &&
	idOuNul(v.piece_conservee) &&
	typeof v.effet === 'string';

export type DecisionPaire = 'fusion' | 'lien' | 'distinct';

/** Motif de la décision : le serveur exige un texte non vide de 1000 octets au plus. */
export const MOTIF_DECISION_MAX = 1000;

function base(cabinet: Uuid, dossier: Uuid): string {
	return `/api/cabinets/${cabinet}/dossiers/${dossier}`;
}

/** Une page de la file (50 par défaut), après le curseur `apres` s'il y en a un. */
export function listerFile(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	apres: string | null = null
): Promise<PageFile> {
	const p = new URLSearchParams({ limite: '50' });
	if (apres !== null && curseurOuNul(apres)) p.set('apres', apres);
	return api.lire(`${base(cabinet, dossier)}/file-validation?${p.toString()}`, estPageFile);
}

export async function listerPages(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	piece: Uuid
): Promise<PageImage[]> {
	const { pages } = await api.lire(
		`${base(cabinet, dossier)}/pieces/${piece}/pages`,
		estPagesImages
	);
	return pages;
}

/**
 * Adresse de l'image d'une page : **toujours la route de l'API** (jamais une adresse de stockage ni
 * une adresse fournie par le serveur), pour un `<img>` de la même origine (CSP `img-src 'self'`).
 */
export function adresseImage(cabinet: Uuid, dossier: Uuid, piece: Uuid, page: number): string {
	const n = Number.isSafeInteger(page) && page >= 1 ? page : 1;
	return `${base(cabinet, dossier)}/pieces/${piece}/image?page=${n}`;
}

export function listerDoublons(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	piece: Uuid
): Promise<Doublon[]> {
	return api.lire(`${base(cabinet, dossier)}/pieces/${piece}/doublons`, estListeDoublons);
}

/**
 * Décision humaine sur une paire de pièces. Une fusion cite la pièce **conservée** (l'une des deux) ;
 * `lien` et `distinct` n'en citent aucune.
 */
export function deciderDoublon(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	piece: Uuid,
	d: { autre: Uuid; couche: number; decision: DecisionPaire; conservee?: Uuid; motif: string }
): Promise<ResultatDecision> {
	const corps: Record<string, unknown> = {
		autre: d.autre,
		couche: d.couche,
		decision: d.decision,
		motif: d.motif
	};
	if (d.decision === 'fusion' && d.conservee !== undefined) corps.conservee = d.conservee;
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/pieces/${piece}/doublons/decision`,
		estResultatDecision,
		corps
	);
}

/** Réponse du rejet : la pièce, renvoyée au traitement manuel, est de nouveau retraitable. */
export interface ResultatRejet {
	brouillon: Uuid;
	piece: Uuid;
	rejetee: boolean;
	/** `true` : rejet déjà inscrit (rejeu), rien n'a été écrit de plus. */
	deja_rejetee: boolean;
}

export const estResultatRejet: Garde<ResultatRejet> = (v): v is ResultatRejet =>
	estObjet(v) &&
	estId(v.brouillon) &&
	estId(v.piece) &&
	typeof v.rejetee === 'boolean' &&
	typeof v.deja_rejetee === 'boolean';

/**
 * Motif d'un rejet ou d'un retraitement : texte non vide, 1000 octets au plus, sans caractère de
 * contrôle ni de format (`pieces::texte_sur` : même définition côté écran, `api/texte.ts`) ; mêmes
 * règles que la décision d'un doublon (`routes/brouillard/rejet.rs`, `routes/pieces.rs`).
 */
export const MOTIF_ACTION_MAX = MOTIF_DECISION_MAX;

/**
 * Rejette la proposition : acte humain explicite (`RejeterProposition`). Le brouillon est supprimé,
 * la pièce est renvoyée au traitement manuel (code `rejetee`), le rejet est gardé avec son motif.
 * `version` : celle du brouillon **affiché** (verrou optimiste ; 409 `brouillon_perime` sinon).
 */
export function rejeterProposition(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	brouillon: Uuid,
	version: number,
	motif: string
): Promise<ResultatRejet> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/file-validation/${brouillon}/rejet`,
		estResultatRejet,
		{ version, motif }
	);
}

/**
 * Relance le traitement d'une pièce en traitement manuel (`RetraiterPiece`). Le corps ne porte que le
 * motif : `motif_client` est réservé aux pièces déposées par le portail, hors de cet écran.
 * 409 `piece_non_retraitable` si la pièce n'est pas (ou plus) en traitement manuel.
 */
export function retraiterPiece(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	piece: Uuid,
	motif: string
): Promise<Piece> {
	return api.muter('POST', `${base(cabinet, dossier)}/pieces/${piece}/retraitement`, estPiece, {
		motif
	});
}

/** Un brouillon du lot, avec la version **affichée** par la file (verrou optimiste). */
export interface ElementLotEleves {
	brouillon: Uuid;
	version: number;
}

export interface ResultatElementLot {
	brouillon: Uuid;
	/** `valide` : écriture créée ; `deja_valide` : rejeu, rien n'a été écrit pour lui. */
	resultat: 'valide' | 'deja_valide';
	numero: string | null;
}

export interface ResultatLotEleves {
	elements: ResultatElementLot[];
	valides: number;
	deja_valides: number;
}

const estElementLot = (v: unknown): v is ResultatElementLot =>
	estObjet(v) &&
	estId(v.brouillon) &&
	(v.resultat === 'valide' || v.resultat === 'deja_valide') &&
	(v.numero === undefined || typeof v.numero === 'string');

export const estResultatLotEleves: Garde<ResultatLotEleves> = (v): v is ResultatLotEleves =>
	estObjet(v) &&
	tableauDe(v.elements, estElementLot) &&
	entier(v.valides) &&
	entier(v.deja_valides);

/**
 * Validation par lot des « élevés » : acte humain explicite, **session fraîche** exigée (l'appelant
 * passe par `executerSensible`), **tout ou rien** (`409 lot_refuse` avec les couples
 * (brouillon, code) des refus ; `400 lot_trop_grand` au-delà de `limites.lot_eleves_max`).
 */
export async function validerLotEleves(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	brouillons: readonly ElementLotEleves[]
): Promise<ResultatLotEleves> {
	const r = await api.muter(
		'POST',
		`${base(cabinet, dossier)}/file-validation/validation-par-lot`,
		estResultatLotEleves,
		{ brouillons }
	);
	return {
		...r,
		elements: r.elements.map((e) => ({ ...e, numero: e.numero ?? null }))
	};
}
