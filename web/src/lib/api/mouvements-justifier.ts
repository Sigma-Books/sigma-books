// Tableau des mouvements à justifier (L4, PR 13b-4 ; écran PR 17b-1 ; spec §9.6) :
// `GET …/mouvements-a-justifier` (`crates/api/src/serveur/routes/demandes_client.rs`), lecture
// seule sous `CreerDemandeClient` (administrateur, valideur, collaborateur ; le serveur décide).
//
// Le libellé d'une ligne vient d'un fichier de relevé : donnée **non fiable**, réservée au cabinet,
// toujours rendue comme du texte et accompagnée de ses alertes. Les montants sont des chaînes
// décimales exactes (jamais de `number`).

import type { ClientApi } from './client.ts';
import { chaines, curseurOuNul, entier, estId, estObjet, tableauDe } from './gardes.ts';
import type { Garde, Uuid } from './types.ts';

/** États d'une ligne (`base/mouvements_justifier.rs::ETATS`) : un test compare cette liste à la source Rust. */
export const ETATS_MOUVEMENT = ['aucune', 'ouverte', 'repondue', 'traitee', 'annulee'] as const;
export type EtatMouvement = (typeof ETATS_MOUVEMENT)[number];

export const estEtatMouvement = (v: unknown): v is EtatMouvement =>
	typeof v === 'string' && (ETATS_MOUVEMENT as readonly string[]).includes(v);

/** Taille d'une page (le serveur admet 1 à 100). */
export const PAGE_MOUVEMENTS = 50;

export interface PeriodeSynthese {
	id: Uuid;
	debut: string;
	fin: string;
	exercice: string;
}

/** Une ligne de la synthèse : période, devise et état. */
export interface GroupeSynthese {
	/** `null` : mouvements datés hors de toute période du dossier. */
	periode: PeriodeSynthese | null;
	/** `null` seulement si la devise du fichier est illisible. */
	devise: string | null;
	etat: EtatMouvement;
	lignes: number;
	/** Somme des entrées (montants positifs), décimal exact. */
	entrees: string;
	/** Somme des sorties (montants négatifs), décimal exact. */
	sorties: string;
	demandes: number;
	/** Nombres seulement : jamais le texte des réponses du client. */
	reponses: number;
	pieces: number;
}

export interface AlerteLigne {
	champ: string;
	code: string;
}

export interface CompteTresorerie {
	id: Uuid;
	nom: string;
	compte: string;
	journal: string;
}

export interface LigneMouvement {
	id: Uuid;
	date: string;
	/** Montant **restant à justifier**, décimal signé (entrée positive, sortie négative). */
	montant: string;
	/** Montant de la ligne de relevé (différent après un reclassement partiel). */
	montant_releve: string;
	devise: string | null;
	libelle: string;
	alertes: AlerteLigne[];
	compte_tresorerie: CompteTresorerie | null;
	periode: Uuid | null;
	etat: EtatMouvement;
	demande: Uuid | null;
}

export interface Tableau {
	synthese: GroupeSynthese[];
	/** Faux si la synthèse a été tronquée côté serveur. */
	synthese_complete: boolean;
	lignes: LigneMouvement[];
	total: number;
	suivant?: string | null;
}

const DECIMAL = /^-?\d{1,30}(\.\d{1,12})?$/;
const CODE = /^[a-z0-9_]{1,64}$/;
const estDecimal = (v: unknown): v is string => typeof v === 'string' && DECIMAL.test(v);
const deviseOuNul = (v: unknown): v is string | null =>
	v === null || (typeof v === 'string' && /^[A-Z]{3}$/.test(v));
const idOuNul = (v: unknown): v is Uuid | null => v === null || estId(v);

const estPeriode = (v: unknown): v is PeriodeSynthese =>
	estObjet(v) && estId(v.id) && chaines(v, ['debut', 'fin', 'exercice']);

const estGroupe = (v: unknown): v is GroupeSynthese =>
	estObjet(v) &&
	(v.periode === null || estPeriode(v.periode)) &&
	deviseOuNul(v.devise) &&
	estEtatMouvement(v.etat) &&
	entier(v.lignes) &&
	estDecimal(v.entrees) &&
	estDecimal(v.sorties) &&
	entier(v.demandes) &&
	entier(v.reponses) &&
	entier(v.pieces);

const estAlerte = (v: unknown): v is AlerteLigne =>
	estObjet(v) && typeof v.champ === 'string' && typeof v.code === 'string' && CODE.test(v.code);

const estCompte = (v: unknown): v is CompteTresorerie =>
	estObjet(v) && estId(v.id) && chaines(v, ['nom', 'compte', 'journal']);

const estLigne = (v: unknown): v is LigneMouvement =>
	estObjet(v) &&
	estId(v.id) &&
	chaines(v, ['date', 'libelle']) &&
	estDecimal(v.montant) &&
	estDecimal(v.montant_releve) &&
	deviseOuNul(v.devise) &&
	tableauDe(v.alertes, estAlerte) &&
	(v.compte_tresorerie === null || estCompte(v.compte_tresorerie)) &&
	idOuNul(v.periode) &&
	estEtatMouvement(v.etat) &&
	idOuNul(v.demande);

export const estTableau: Garde<Tableau> = (v): v is Tableau =>
	estObjet(v) &&
	tableauDe(v.synthese, estGroupe) &&
	typeof v.synthese_complete === 'boolean' &&
	tableauDe(v.lignes, estLigne) &&
	entier(v.total) &&
	curseurOuNul(v.suivant);

/** Filtres du tableau ; `null` : pas de filtre. */
export interface FiltresMouvements {
	exercice: Uuid | null;
	periode: Uuid | null;
	etat: EtatMouvement | null;
	/** Code devise en majuscules, trois lettres. */
	devise: string | null;
}

export const SANS_FILTRE: FiltresMouvements = {
	exercice: null,
	periode: null,
	etat: null,
	devise: null
};

/** Paramètres de la requête : seuls les filtres posés et le curseur, valeurs déjà validées. */
export function parametres(f: FiltresMouvements, apres: string | null): URLSearchParams {
	const p = new URLSearchParams({ limite: String(PAGE_MOUVEMENTS) });
	if (f.exercice !== null) p.set('exercice', f.exercice);
	if (f.periode !== null) p.set('periode', f.periode);
	if (f.etat !== null && estEtatMouvement(f.etat)) p.set('etat', f.etat);
	if (f.devise !== null && /^[A-Z]{3}$/.test(f.devise)) p.set('devise', f.devise);
	if (apres !== null && curseurOuNul(apres)) p.set('apres', apres);
	return p;
}

/** Une page du tableau (synthèse, total et lignes d'un même instantané côté serveur). */
export function lireTableau(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	filtres: FiltresMouvements,
	apres: string | null = null
): Promise<Tableau> {
	return api.lire(
		`/api/cabinets/${cabinet}/dossiers/${dossier}/mouvements-a-justifier?${parametres(filtres, apres).toString()}`,
		estTableau
	);
}
