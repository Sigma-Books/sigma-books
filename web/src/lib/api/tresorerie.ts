// Comptes de trésorerie, avertissements de solde, arrêté de caisse : types, gardes et appels des
// routes `…/dossiers/{dossier}/tresorerie/…` (`crates/api/src/serveur/routes/tresorerie.rs`, ADR 0034
// points 1 à 3).
//
// Le serveur décide de tout : numérotation assistée du sous-compte et du journal, solde, avertissements
// (jamais un refus), écart de l'arrêté et brouillon d'écart. L'interface met en forme la demande et affiche
// la réponse telle quelle ; les montants restent des chaînes décimales exactes.

import { estDateIso } from '../dates.ts';
import type { ClientApi } from './client.ts';
import {
	estCode,
	estDate,
	estDateNulle,
	estId,
	estIdNul,
	estInstant,
	estNumero,
	estObjet,
	estRefCompte,
	estSigne,
	estTexte,
	identifiant,
	racine,
	requete,
	type RefCompte
} from './commun-tresorerie.ts';
import { tableauDe } from './gardes.ts';
import type { Garde, Uuid } from './types.ts';

export type TypeTresorerie = 'banque' | 'caisse' | 'portefeuille';
export const TYPES_TRESORERIE: readonly TypeTresorerie[] = ['banque', 'caisse', 'portefeuille'];

/** Avertissement de solde ou d'arrêté : code stable, jamais un refus. */
export interface AvertissementTresorerie {
	code: string;
	compte?: string;
	solde?: string;
	plafond?: string;
	/** Code du refus qui a empêché le brouillon d'écart (`brouillon_ecart_non_cree`). */
	raison?: string;
}

export interface CompteTresorerie {
	id: Uuid;
	type: TypeTresorerie;
	nom: string;
	compte: RefCompte;
	journal: { id: Uuid; code: string };
	devise: string;
	plafond: string | null;
	compte_excedent: RefCompte | null;
	compte_manquant: RefCompte | null;
	archive: boolean;
	/** Solde des écritures validées (débit positif), à la date `au` si elle est donnée. */
	solde: string;
	au: string | null;
	avertissements: AvertissementTresorerie[];
}

export interface VirementInterne {
	numero: string;
	intitule: string;
	solde: string;
}

export interface VirementsInternes {
	au: string | null;
	comptes: VirementInterne[];
	avertissements: AvertissementTresorerie[];
}

export interface ArreteCaisse {
	id: Uuid;
	compte_tresorerie: Uuid;
	date: string;
	montant_compte: string;
	solde_comptable: string;
	ecart: string;
	piece: Uuid;
	/** Brouillon d'écart proposé, absent sans écart ou sans compte d'écart désigné. */
	brouillon: Uuid | null;
	arrete_par: Uuid;
	arrete_le: string;
}

/** Réponse de la création d'un arrêté : l'arrêté et ses avertissements. */
export type ArreteCree = ArreteCaisse & { avertissements: AvertissementTresorerie[] };

// --- Gardes -----------------------------------------------------------------------------------

export const estTypeTresorerie = (v: unknown): v is TypeTresorerie =>
	typeof v === 'string' && (TYPES_TRESORERIE as readonly string[]).includes(v);

export function estAvertissementTresorerie(v: unknown): v is AvertissementTresorerie {
	return (
		estObjet(v) &&
		estCode(v.code) &&
		(v.compte === undefined || estNumero(v.compte)) &&
		(v.solde === undefined || estSigne(v.solde)) &&
		(v.plafond === undefined || estSigne(v.plafond)) &&
		(v.raison === undefined || estCode(v.raison))
	);
}

const estRefNulle = (v: unknown): v is RefCompte | null => v === null || estRefCompte(v);

export const estCompteTresorerie: Garde<CompteTresorerie> = (v): v is CompteTresorerie =>
	estObjet(v) &&
	estId(v.id) &&
	estTypeTresorerie(v.type) &&
	estTexte(v.nom) &&
	estRefCompte(v.compte) &&
	estObjet(v.journal) &&
	estId(v.journal.id) &&
	estTexte(v.journal.code) &&
	estTexte(v.devise) &&
	(v.plafond === null || estSigne(v.plafond)) &&
	estRefNulle(v.compte_excedent) &&
	estRefNulle(v.compte_manquant) &&
	typeof v.archive === 'boolean' &&
	estSigne(v.solde) &&
	estDateNulle(v.au) &&
	tableauDe(v.avertissements, estAvertissementTresorerie);

export const estListeComptes: Garde<{ comptes: CompteTresorerie[] }> = (
	v
): v is { comptes: CompteTresorerie[] } => estObjet(v) && tableauDe(v.comptes, estCompteTresorerie);

export const estVirementsInternes: Garde<VirementsInternes> = (v): v is VirementsInternes =>
	estObjet(v) &&
	estDateNulle(v.au) &&
	tableauDe(
		v.comptes,
		(c): c is VirementInterne =>
			estObjet(c) && estNumero(c.numero) && estTexte(c.intitule) && estSigne(c.solde)
	) &&
	tableauDe(v.avertissements, estAvertissementTresorerie);

function estArrete(v: unknown): v is ArreteCaisse {
	return (
		estObjet(v) &&
		estId(v.id) &&
		estId(v.compte_tresorerie) &&
		estDate(v.date) &&
		estSigne(v.montant_compte) &&
		estSigne(v.solde_comptable) &&
		estSigne(v.ecart) &&
		estId(v.piece) &&
		estIdNul(v.brouillon) &&
		estId(v.arrete_par) &&
		estInstant(v.arrete_le)
	);
}

export const estListeArretes: Garde<{ arretes: ArreteCaisse[] }> = (
	v
): v is { arretes: ArreteCaisse[] } => estObjet(v) && tableauDe(v.arretes, estArrete);

export const estArreteCree: Garde<ArreteCree> = (v): v is ArreteCree =>
	estArrete(v) &&
	tableauDe(
		(v as unknown as { avertissements?: unknown }).avertissements,
		estAvertissementTresorerie
	);

// --- Corps ------------------------------------------------------------------------------------

/** Corps de création : le serveur crée le sous-compte et le journal (ou reprend un journal existant). */
export interface CorpsCreationCompte {
	type: TypeTresorerie;
	nom: string;
	/** Segment du sous-compte (`05`), sinon le premier libre. Exclusif de `journal_existant`. */
	segment?: string;
	/** Code du journal à créer, sinon le premier libre. Exclusif de `journal_existant`. */
	code_journal?: string;
	/** Code d'un journal de trésorerie existant à reprendre tel quel. */
	journal_existant?: string;
	/** Plafond de caisse (caisse seulement), montant décimal strictement positif. */
	plafond?: string;
}

/** Corps de modification : un champ absent est inchangé, `null` efface (plafond, comptes d'écart). */
export interface CorpsModificationCompte {
	nom?: string;
	plafond?: string | null;
	compte_excedent?: string | null;
	compte_manquant?: string | null;
	archive?: boolean;
}

export interface CorpsArrete {
	date: string;
	montant_compte: string;
	detail: string[];
}

/** Lignes de détail du procès-verbal : non vides, bornées (le serveur en admet 190). */
export const DETAIL_ARRETE_MAX = 190;

export function corpsArrete(date: string, montant: string, detail: readonly string[]): CorpsArrete {
	if (!estDateIso(date)) throw new TypeError('date');
	return {
		date,
		montant_compte: montant,
		detail: detail.map((l) => l.trim()).filter((l) => l !== '')
	};
}

// --- Appels -----------------------------------------------------------------------------------

const base = (cabinet: Uuid, dossier: Uuid) => `${racine(cabinet, dossier)}/tresorerie`;

function au(date: string | undefined): string {
	if (date === undefined) return '';
	if (!estDateIso(date)) throw new TypeError('date');
	return requete([['au', date]]);
}

/** Comptes de trésorerie du dossier, avec solde et avertissements (à la date `au` si elle est donnée). */
export async function listerComptesTresorerie(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	date?: string
): Promise<CompteTresorerie[]> {
	return (await api.lire(`${base(cabinet, dossier)}/comptes${au(date)}`, estListeComptes)).comptes;
}

export function lireCompteTresorerie(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	date?: string
): Promise<CompteTresorerie> {
	return api.lire(
		`${base(cabinet, dossier)}/comptes/${identifiant(compte)}${au(date)}`,
		estCompteTresorerie
	);
}

export function creerCompteTresorerie(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	corps: CorpsCreationCompte
): Promise<CompteTresorerie> {
	return api.muter('POST', `${base(cabinet, dossier)}/comptes`, estCompteTresorerie, corps);
}

export function modifierCompteTresorerie(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	corps: CorpsModificationCompte
): Promise<CompteTresorerie> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/comptes/${identifiant(compte)}/modification`,
		estCompteTresorerie,
		corps
	);
}

export function lireVirementsInternes(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	date?: string
): Promise<VirementsInternes> {
	return api.lire(`${base(cabinet, dossier)}/virements-internes${au(date)}`, estVirementsInternes);
}

export function arreterCaisse(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	corps: CorpsArrete
): Promise<ArreteCree> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/comptes/${identifiant(compte)}/arretes`,
		estArreteCree,
		corps
	);
}

export async function listerArretes(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string
): Promise<ArreteCaisse[]> {
	return (
		await api.lire(
			`${base(cabinet, dossier)}/comptes/${identifiant(compte)}/arretes`,
			estListeArretes
		)
	).arretes;
}

/** Motifs de refus de la trésorerie, avec leur statut (`erreur.rs`) ; chacun a son message. */
export const MOTIFS_TRESORERIE = [
	['tresorerie_devise_etrangere', 422],
	['tresorerie_pas_une_caisse', 422],
	['tresorerie_parametre_invalide', 422],
	['compte_tresorerie_archive', 409],
	['journal_deja_tresorerie', 409],
	['numerotation_tresorerie_epuisee', 409],
	['dossier_arretes_de_caisse', 409],
	['tresorerie_type_incoherent', 409]
] as const;
