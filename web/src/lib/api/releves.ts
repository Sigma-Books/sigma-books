// Relevés importés : profils d'import, dépôt d'un CSV, analyse (aperçu), import, lignes, règles de
// suggestion, compte d'attente et propositions de brouillon. Types, gardes et appels des routes
// `…/dossiers/{dossier}/releves/…` (`crates/api/src/serveur/routes/releves.rs`, ADR 0034 points 4 à 8).
//
// Le serveur décide de tout : reconnaissance du type texte, limites de taille et de lignes, lecture
// par le profil (date, nombre, signe), doublons, contrôle des soldes, règles, brouillons. Le contenu
// d'un relevé n'est jamais gardé dans le navigateur : le fichier part brut, puis seule la réponse du
// serveur (aperçu, lignes) est affichée, à l'écran, comme texte.

import { estDateIso } from '../dates.ts';
import type { ClientApi } from './client.ts';
import {
	curseurOuNul,
	entier,
	estCode,
	estDate,
	estDateNulle,
	estId,
	estIdNul,
	estInstant,
	estNumero,
	estObjet,
	estSigne,
	estSigneNul,
	estTexte,
	estTexteNul,
	identifiant,
	racine,
	requete
} from './commun-tresorerie.ts';
import { empreinteSha256 } from './pieces.ts';
import { tableauDe } from './gardes.ts';
import type { Garde, Uuid } from './types.ts';

const base = (cabinet: Uuid, dossier: Uuid) => `${racine(cabinet, dossier)}/releves`;

const estEmpreinte = (v: unknown): v is string => typeof v === 'string' && /^[0-9a-f]{64}$/.test(v);
const estPositif = (v: unknown): v is number => entier(v) && v >= 0;

// --- Profils ----------------------------------------------------------------------------------

/** Colonne d'un profil : rang (0 = première) ou titre. */
export type Colonne = number | string;

export interface ColonnesProfil {
	date: Colonne;
	date_valeur?: Colonne;
	libelle?: Colonne;
	reference?: Colonne;
	montant?: Colonne;
	debit?: Colonne;
	credit?: Colonne;
	solde?: Colonne;
	devise?: Colonne;
	identifiant_transaction?: Colonne;
}

/** Profil d'import (`formats::releve::ProfilBrut`) : une donnée, pas du code. */
export interface ProfilReleve {
	encodage: string;
	delimiteur: string;
	guillemet?: string;
	lignes_entete?: number;
	lignes_pied?: number;
	format_date: string;
	separateur_decimal: string;
	separateur_milliers?: string;
	signe_inverse?: boolean;
	colonnes: ColonnesProfil;
}

/** Encodages de la liste fermée du serveur (`formats::releve::Encodage::libelles_admis`). */
export const ENCODAGES_RELEVE = [
	'utf-8',
	'windows-1252',
	'iso-8859-1',
	'iso-8859-2',
	'iso-8859-3',
	'iso-8859-4',
	'iso-8859-5',
	'iso-8859-6',
	'iso-8859-7',
	'iso-8859-8',
	'iso-8859-9',
	'iso-8859-10',
	'iso-8859-13',
	'iso-8859-14',
	'iso-8859-15',
	'iso-8859-16'
] as const;

export const CHAMPS_COLONNES = [
	'date',
	'date_valeur',
	'libelle',
	'reference',
	'montant',
	'debit',
	'credit',
	'solde',
	'devise',
	'identifiant_transaction'
] as const;
export type ChampColonne = (typeof CHAMPS_COLONNES)[number];

const estColonne = (v: unknown): v is Colonne =>
	(entier(v) && v >= 0) || (typeof v === 'string' && v.length <= 200);

export function estProfilReleve(v: unknown): v is ProfilReleve {
	if (!estObjet(v) || !estObjet(v.colonnes)) return false;
	const c = v.colonnes;
	return (
		estTexte(v.encodage) &&
		estTexte(v.delimiteur) &&
		(v.guillemet === undefined || estTexte(v.guillemet)) &&
		(v.lignes_entete === undefined || estPositif(v.lignes_entete)) &&
		(v.lignes_pied === undefined || estPositif(v.lignes_pied)) &&
		estTexte(v.format_date) &&
		estTexte(v.separateur_decimal) &&
		(v.separateur_milliers === undefined || estTexte(v.separateur_milliers)) &&
		(v.signe_inverse === undefined || typeof v.signe_inverse === 'boolean') &&
		estColonne(c.date) &&
		CHAMPS_COLONNES.every((k) => c[k] === undefined || estColonne(c[k]))
	);
}

export interface VersionProfil {
	version: number;
	nom: string;
	empreinte: string;
	cree_par: Uuid;
	cree_le: string;
}

export interface Profil {
	id: Uuid;
	version: number;
	nom: string;
	profil: ProfilReleve;
	empreinte: string;
	cree_par: Uuid;
	cree_le: string;
	/** Présent sur la lecture d'un profil : toutes ses versions. */
	versions?: VersionProfil[];
}

const estVersionProfil = (v: unknown): v is VersionProfil =>
	estObjet(v) &&
	estPositif(v.version) &&
	estTexte(v.nom) &&
	estEmpreinte(v.empreinte) &&
	estId(v.cree_par) &&
	estInstant(v.cree_le);

export const estProfil: Garde<Profil> = (v): v is Profil =>
	estObjet(v) &&
	estId(v.id) &&
	estPositif(v.version) &&
	estTexte(v.nom) &&
	estProfilReleve(v.profil) &&
	estEmpreinte(v.empreinte) &&
	estId(v.cree_par) &&
	estInstant(v.cree_le) &&
	(v.versions === undefined || tableauDe(v.versions, estVersionProfil));

export interface PageProfils {
	profils: Profil[];
	suivant: string | null;
}

export const estPageProfils: Garde<PageProfils> = (v): v is PageProfils =>
	estObjet(v) && tableauDe(v.profils, estProfil) && curseurOuNul(v.suivant);

export function listerProfils(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	apres?: string
): Promise<PageProfils> {
	return api.lire(
		`${base(cabinet, dossier)}/profils${requete([
			['limite', 100],
			['apres', apres === undefined ? undefined : identifiant(apres)]
		])}`,
		estPageProfils
	);
}

export function lireProfil(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	profil: string,
	version?: number
): Promise<Profil> {
	return api.lire(
		`${base(cabinet, dossier)}/profils/${identifiant(profil)}${requete([['version', version]])}`,
		estProfil
	);
}

export function creerProfil(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	nom: string,
	profil: ProfilReleve
): Promise<Profil> {
	return api.muter('POST', `${base(cabinet, dossier)}/profils`, estProfil, {
		nom: nom.trim(),
		profil
	});
}

/** Nouvelle version d'un profil (ajout seul : une version publiée ne change jamais). */
export function versionnerProfil(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	profil: string,
	nom: string,
	contenu: ProfilReleve
): Promise<Profil> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/profils/${identifiant(profil)}/versions`,
		estProfil,
		{ nom: nom.trim(), profil: contenu }
	);
}

// --- Dépôts -----------------------------------------------------------------------------------

export interface DepotReleve {
	id: Uuid;
	compte_tresorerie: Uuid;
	piece: Uuid;
	empreinte: string;
	taille: number;
	/** Nom d'origine du fichier : texte libre, à afficher comme texte (peut citer un identifiant bancaire). */
	nom: string | null;
	statut_probant: string;
	ecartee: boolean;
	depose_par: Uuid;
	depose_le: string;
}

export const estDepotReleve: Garde<DepotReleve> = (v): v is DepotReleve =>
	estObjet(v) &&
	estId(v.id) &&
	estId(v.compte_tresorerie) &&
	estId(v.piece) &&
	estEmpreinte(v.empreinte) &&
	estPositif(v.taille) &&
	estTexteNul(v.nom) &&
	estCode(v.statut_probant) &&
	typeof v.ecartee === 'boolean' &&
	estId(v.depose_par) &&
	estInstant(v.depose_le);

/** Réponse du dépôt : 201 (nouveau dépôt) ou 200 (fichier identique déjà déposé, rien n'est stocké). */
export type ResultatDepotReleve =
	{ doublon: false; depot: DepotReleve } | { doublon: true; depots: DepotReleve[] };

const estDoublonDepot = (v: unknown): v is { doublon: true; depots: DepotReleve[] } =>
	estObjet(v) && v.doublon === true && tableauDe(v.depots, estDepotReleve);

const estReponseDepot = (v: unknown): v is DepotReleve | { doublon: true; depots: DepotReleve[] } =>
	estDepotReleve(v) || estDoublonDepot(v);

/**
 * Nom de fichier sûr pour le paramètre `nom` : sans chemin ni caractère de contrôle, borné à
 * 255 octets. C'est le seul élément du fichier qui part dans l'adresse ; le contenu part dans le corps.
 */
export function nomReleveSur(nom: string): string {
	const net = [...nom]
		.filter((c) => {
			const code = c.codePointAt(0) ?? 0;
			return code >= 0x20 && code !== 0x7f;
		})
		.join('')
		.replaceAll('\\', '_')
		.replaceAll('/', '_')
		.trim();
	let borne = net;
	while (new TextEncoder().encode(borne).length > 255) borne = borne.slice(0, -1);
	return borne;
}

/**
 * Dépose le fichier sur un compte de trésorerie. Le fichier part brut, **jamais gardé** par
 * l'interface (ni stockage, ni adresse, ni console) ; son empreinte SHA-256 est annoncée et
 * recontrôlée par le serveur, qui borne la taille pendant la réception (413) et refuse un fichier
 * qui n'est pas du texte (415 `type_non_admis`, 422 `releve_*`).
 */
export async function deposerReleve(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string,
	fichier: File
): Promise<ResultatDepotReleve> {
	const empreinte = await empreinteSha256(await fichier.arrayBuffer());
	const nom = nomReleveSur(fichier.name);
	const corps = new Blob([fichier], { type: 'application/octet-stream' });
	const reponse = await api.muter(
		'POST',
		`${base(cabinet, dossier)}/comptes/${identifiant(compte)}/depots${requete([
			['empreinte', empreinte],
			['nom', nom === '' ? undefined : nom]
		])}`,
		estReponseDepot,
		corps
	);
	return 'doublon' in reponse
		? { doublon: true, depots: reponse.depots }
		: { doublon: false, depot: reponse };
}

export const estListeDepots: Garde<DepotReleve[]> = (v): v is DepotReleve[] =>
	tableauDe(v, estDepotReleve);

export function listerDepots(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte?: string
): Promise<DepotReleve[]> {
	return api.lire(
		`${base(cabinet, dossier)}/depots${requete([['compte', compte === undefined ? undefined : identifiant(compte)]])}`,
		estListeDepots
	);
}

// --- Analyse (aperçu) -------------------------------------------------------------------------

/** Alerte d'un texte du fichier : jamais rendu sans elle (formule, caractère bidirectionnel). */
export interface AlerteLigne {
	champ: string;
	code: string;
}

export interface AlerteAnalyse extends AlerteLigne {
	ligne: number;
}

export interface LigneApercu {
	ligne: number;
	date: string;
	date_valeur: string | null;
	libelle: string;
	reference: string | null;
	montant: string;
	solde: string | null;
	devise: string | null;
	identifiant_transaction: string | null;
	alertes: AlerteLigne[];
}

export interface Analyse {
	depot: Uuid;
	profil: Uuid;
	version: number;
	empreinte: string;
	statut_probant: string;
	colonnes: { champ: string; rang?: number; titre?: string }[];
	nombre_lignes: number;
	totaux: { entrees: string | null; sorties: string | null; net: string | null };
	premiere_date: string | null;
	derniere_date: string | null;
	premier_solde: string | null;
	dernier_solde: string | null;
	nombre_alertes: number;
	alertes: AlerteAnalyse[];
	lignes: LigneApercu[];
}

const estAlerteLigne = (v: unknown): v is AlerteLigne =>
	estObjet(v) && estCode(v.champ) && estCode(v.code);

const estLigneApercu = (v: unknown): v is LigneApercu =>
	estObjet(v) &&
	estPositif(v.ligne) &&
	estDate(v.date) &&
	estDateNulle(v.date_valeur) &&
	estTexte(v.libelle) &&
	estTexteNul(v.reference) &&
	estSigne(v.montant) &&
	estSigneNul(v.solde) &&
	estTexteNul(v.devise) &&
	estTexteNul(v.identifiant_transaction) &&
	tableauDe(v.alertes, estAlerteLigne);

export const estAnalyse: Garde<Analyse> = (v): v is Analyse =>
	estObjet(v) &&
	estId(v.depot) &&
	estId(v.profil) &&
	estPositif(v.version) &&
	estEmpreinte(v.empreinte) &&
	estCode(v.statut_probant) &&
	tableauDe(
		v.colonnes,
		(c): c is { champ: string } =>
			estObjet(c) &&
			estCode(c.champ) &&
			(c.rang === undefined || estPositif(c.rang)) &&
			(c.titre === undefined || estTexte(c.titre))
	) &&
	estPositif(v.nombre_lignes) &&
	estObjet(v.totaux) &&
	estSigneNul(v.totaux.entrees) &&
	estSigneNul(v.totaux.sorties) &&
	estSigneNul(v.totaux.net) &&
	estDateNulle(v.premiere_date) &&
	estDateNulle(v.derniere_date) &&
	estSigneNul(v.premier_solde) &&
	estSigneNul(v.dernier_solde) &&
	estPositif(v.nombre_alertes) &&
	tableauDe(
		v.alertes,
		(a): a is AlerteAnalyse => estObjet(a) && estPositif(a.ligne) && estAlerteLigne(a)
	) &&
	tableauDe(v.lignes, estLigneApercu);

/** Aperçu : relit le dépôt avec le profil, sans rien écrire. `lignes` borne l'aperçu (100 au plus). */
export function analyserDepot(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	depot: string,
	profil: string,
	options: { version?: number; lignes?: number } = {}
): Promise<Analyse> {
	return api.lire(
		`${base(cabinet, dossier)}/depots/${identifiant(depot)}/analyse/${identifiant(profil)}${requete(
			[
				['version', options.version],
				['lignes', options.lignes]
			]
		)}`,
		estAnalyse
	);
}

// --- Imports et lignes ------------------------------------------------------------------------

export interface ImportReleve {
	id: Uuid;
	compte_tresorerie: Uuid;
	depot: Uuid;
	profil: Uuid;
	profil_version: number;
	empreinte: string;
	rang: number;
	solde_debut: string | null;
	solde_fin: string | null;
	/** Origine des soldes : `declares` ou `lus` (valeur du serveur, affichée telle quelle). */
	source_soldes: string | null;
	premiere_date: string | null;
	derniere_date: string | null;
	lignes_lues: number;
	lignes_importees: number;
	lignes_ignorees: number;
	lignes_confirmees: number;
	statut_probant: string;
	importe_par: Uuid;
	importe_le: string;
}

const estImport = (v: unknown): v is ImportReleve =>
	estObjet(v) &&
	estId(v.id) &&
	estId(v.compte_tresorerie) &&
	estId(v.depot) &&
	estId(v.profil) &&
	estPositif(v.profil_version) &&
	estEmpreinte(v.empreinte) &&
	estPositif(v.rang) &&
	estSigneNul(v.solde_debut) &&
	estSigneNul(v.solde_fin) &&
	(v.source_soldes === null || estCode(v.source_soldes)) &&
	estDateNulle(v.premiere_date) &&
	estDateNulle(v.derniere_date) &&
	estPositif(v.lignes_lues) &&
	estPositif(v.lignes_importees) &&
	estPositif(v.lignes_ignorees) &&
	estPositif(v.lignes_confirmees) &&
	estCode(v.statut_probant) &&
	estId(v.importe_par) &&
	estInstant(v.importe_le);

export const estImportReleve: Garde<ImportReleve> = estImport;

export interface PageImports {
	imports: ImportReleve[];
	suivant: string | null;
}

export const estPageImports: Garde<PageImports> = (v): v is PageImports =>
	estObjet(v) && tableauDe(v.imports, estImport) && curseurOuNul(v.suivant);

export type StatutLigne = 'a_proposer' | 'proposee' | 'comptabilisee' | 'a_justifier';
export const STATUTS_LIGNE: readonly StatutLigne[] = [
	'a_proposer',
	'proposee',
	'comptabilisee',
	'a_justifier'
];

export interface LigneReleve {
	id: Uuid;
	import: Uuid;
	/** Rang physique de la ligne dans le fichier. */
	ligne: number;
	date: string;
	date_valeur: string | null;
	/** Libellé du fichier : texte libre, à afficher comme texte (jamais `{@html}`), avec ses alertes. */
	libelle: string;
	reference: string | null;
	/** Montant signé : positif = entrée d'argent. */
	montant: string;
	solde: string | null;
	devise: string | null;
	identifiant_transaction: string | null;
	alertes: AlerteLigne[];
	empreinte: string;
	rang: number;
	confirmee: boolean;
	statut: StatutLigne;
	proposition: { brouillon: Uuid; nature: string; etat: string } | null;
}

const estStatutLigne = (v: unknown): v is StatutLigne =>
	typeof v === 'string' && (STATUTS_LIGNE as readonly string[]).includes(v);

export const estLigneReleve = (v: unknown): v is LigneReleve =>
	estObjet(v) &&
	estId(v.id) &&
	estId(v.import) &&
	estPositif(v.ligne) &&
	estDate(v.date) &&
	estDateNulle(v.date_valeur) &&
	estTexte(v.libelle) &&
	estTexteNul(v.reference) &&
	estSigne(v.montant) &&
	estSigneNul(v.solde) &&
	estTexteNul(v.devise) &&
	estTexteNul(v.identifiant_transaction) &&
	tableauDe(v.alertes, estAlerteLigne) &&
	estEmpreinte(v.empreinte) &&
	estPositif(v.rang) &&
	typeof v.confirmee === 'boolean' &&
	estStatutLigne(v.statut) &&
	(v.proposition === null ||
		(estObjet(v.proposition) &&
			estId(v.proposition.brouillon) &&
			estCode(v.proposition.nature) &&
			estCode(v.proposition.etat)));

export interface PageLignesReleve {
	lignes: LigneReleve[];
	/** Rang physique de la ligne après laquelle reprendre (`apres`), `null` à la dernière page. */
	suivant: number | null;
}

export const estPageLignes: Garde<PageLignesReleve> = (v): v is PageLignesReleve =>
	estObjet(v) &&
	tableauDe(v.lignes, estLigneReleve) &&
	(v.suivant === null || (entier(v.suivant) && v.suivant >= 0));

export function listerImports(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	filtre: { compte?: string; depot?: string; apres?: string } = {}
): Promise<PageImports> {
	const id = (v: string | undefined) => (v === undefined ? undefined : identifiant(v));
	return api.lire(
		`${base(cabinet, dossier)}/imports${requete([
			['compte', id(filtre.compte)],
			['depot', id(filtre.depot)],
			['apres', id(filtre.apres)],
			['limite', 50]
		])}`,
		estPageImports
	);
}

export function lireImport(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	importId: string
): Promise<ImportReleve> {
	return api.lire(`${base(cabinet, dossier)}/imports/${identifiant(importId)}`, estImportReleve);
}

export const LIGNES_PAGE = 100;

export function listerLignesReleve(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	importId: string,
	apres = 0
): Promise<PageLignesReleve> {
	if (!entier(apres) || apres < 0) throw new TypeError('curseur');
	return api.lire(
		`${base(cabinet, dossier)}/imports/${identifiant(importId)}/lignes${requete([
			['limite', LIGNES_PAGE],
			['apres', apres === 0 ? undefined : apres]
		])}`,
		estPageLignes
	);
}

export interface AvertissementImport {
	code: string;
	nombre?: number;
	/** Import précédent cité par `releve_rupture_solde`. */
	import?: Uuid;
}

export interface ResultatImport {
	import: ImportReleve;
	ignorees: { nombre: number; lignes: { ligne: number; ligne_releve: Uuid }[] };
	confirmees: { ligne: number; ligne_releve: Uuid; doublon_de: Uuid; rang: number }[];
	avertissements: AvertissementImport[];
	nombre_alertes: number;
}

export const estResultatImport: Garde<ResultatImport> = (v): v is ResultatImport =>
	estObjet(v) &&
	estImport(v.import) &&
	estObjet(v.ignorees) &&
	estPositif(v.ignorees.nombre) &&
	tableauDe(
		v.ignorees.lignes,
		(l): l is { ligne: number } => estObjet(l) && estPositif(l.ligne) && estId(l.ligne_releve)
	) &&
	tableauDe(
		v.confirmees,
		(c): c is { ligne: number } =>
			estObjet(c) &&
			estPositif(c.ligne) &&
			estId(c.ligne_releve) &&
			estId(c.doublon_de) &&
			estPositif(c.rang)
	) &&
	tableauDe(
		v.avertissements,
		(a): a is AvertissementImport =>
			estObjet(a) &&
			estCode(a.code) &&
			(a.nombre === undefined || estPositif(a.nombre)) &&
			(a.import === undefined || estId(a.import))
	) &&
	estPositif(v.nombre_alertes);

/** Corps facultatif de l'import : soldes déclarés (tous deux) et lignes en doublon jugées distinctes. */
export interface CorpsImport {
	solde_debut?: string;
	solde_fin?: string;
	/** Rangs physiques de lignes en doublon que l'utilisateur confirme comme distinctes. */
	confirmer?: number[];
}

/**
 * Importe les lignes du dépôt avec le profil : lignes brutes en ajout seul, **aucune écriture**. Les
 * doublons sont ignorés et signalés ; un fichier sans ligne nouvelle est refusé (409
 * `releve_deja_importe`) ; des soldes incohérents aussi (422 `releve_soldes_incoherents`).
 */
export function importerDepot(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	depot: string,
	profil: string,
	options: { version?: number; corps?: CorpsImport } = {}
): Promise<ResultatImport> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/depots/${identifiant(depot)}/imports/${identifiant(profil)}${requete([['version', options.version]])}`,
		estResultatImport,
		options.corps ?? {}
	);
}

// --- Règles de suggestion et compte d'attente ------------------------------------------------

export type SensRegle = 'entree' | 'sortie';
export type ModeLibelle = 'contient' | 'ne_contient_pas' | 'expression';
export const MODES_LIBELLE: readonly ModeLibelle[] = ['contient', 'ne_contient_pas', 'expression'];

export interface DefinitionRegle {
	compte_tresorerie?: Uuid | null;
	sens?: SensRegle | null;
	montant_min?: string | null;
	montant_max?: string | null;
	libelle?: { mode: ModeLibelle; valeur: string } | null;
	effet: { compte: string; tiers?: Uuid | null; libelle?: string | null };
}

export interface RegleReleve {
	id: Uuid;
	version: number;
	rang: number;
	actif: boolean;
	nom: string;
	regle: DefinitionRegle;
	empreinte: string;
	cree_par: Uuid;
	cree_le: string;
}

const estDefinition = (v: unknown): v is DefinitionRegle =>
	estObjet(v) &&
	(v.compte_tresorerie == null || estId(v.compte_tresorerie)) &&
	(v.sens == null || v.sens === 'entree' || v.sens === 'sortie') &&
	(v.montant_min == null || estSigne(v.montant_min)) &&
	(v.montant_max == null || estSigne(v.montant_max)) &&
	(v.libelle == null ||
		(estObjet(v.libelle) &&
			(MODES_LIBELLE as readonly unknown[]).includes(v.libelle.mode) &&
			estTexte(v.libelle.valeur))) &&
	estObjet(v.effet) &&
	estNumero(v.effet.compte) &&
	(v.effet.tiers == null || estId(v.effet.tiers)) &&
	(v.effet.libelle == null || estTexte(v.effet.libelle));

export const estRegleReleve: Garde<RegleReleve> = (v): v is RegleReleve =>
	estObjet(v) &&
	estId(v.id) &&
	estPositif(v.version) &&
	estPositif(v.rang) &&
	typeof v.actif === 'boolean' &&
	estTexte(v.nom) &&
	estDefinition(v.regle) &&
	estEmpreinte(v.empreinte) &&
	estId(v.cree_par) &&
	estInstant(v.cree_le);

export interface PageRegles {
	regles: RegleReleve[];
	suivant: string | null;
}

export const estPageRegles: Garde<PageRegles> = (v): v is PageRegles =>
	estObjet(v) && tableauDe(v.regles, estRegleReleve) && curseurOuNul(v.suivant);

export interface CorpsRegleReleve {
	nom: string;
	rang: number;
	actif: boolean;
	regle: DefinitionRegle;
}

export function listerRegles(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	apres?: string
): Promise<PageRegles> {
	return api.lire(
		`${base(cabinet, dossier)}/regles${requete([
			['limite', 100],
			['apres', apres === undefined ? undefined : identifiant(apres)]
		])}`,
		estPageRegles
	);
}

export function creerRegle(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	corps: CorpsRegleReleve
): Promise<RegleReleve> {
	return api.muter('POST', `${base(cabinet, dossier)}/regles`, estRegleReleve, corps);
}

/** Version suivante d'une règle (désactiver : `actif: false`) ; une version publiée ne change jamais. */
export function versionnerRegle(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	regle: string,
	corps: CorpsRegleReleve
): Promise<RegleReleve> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/regles/${identifiant(regle)}/versions`,
		estRegleReleve,
		corps
	);
}

export interface CompteAttente {
	role: string;
	designe: { version: number; compte: string; cree_par: Uuid; cree_le: string } | null;
	/** Suggestions de la donnée `syscohada` (jamais appliquées d'office). */
	suggestions: { numero: string; intitule: string; source: string }[];
	a_confirmer_par: string;
}

export const estCompteAttente: Garde<CompteAttente> = (v): v is CompteAttente =>
	estObjet(v) &&
	estCode(v.role) &&
	(v.designe === null ||
		(estObjet(v.designe) &&
			estPositif(v.designe.version) &&
			estNumero(v.designe.compte) &&
			estId(v.designe.cree_par) &&
			estInstant(v.designe.cree_le))) &&
	tableauDe(
		v.suggestions,
		(s): s is { numero: string } =>
			estObjet(s) && estNumero(s.numero) && estTexte(s.intitule) && estTexte(s.source)
	) &&
	estCode(v.a_confirmer_par);

export function lireCompteAttente(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid
): Promise<CompteAttente> {
	return api.lire(`${base(cabinet, dossier)}/compte-attente`, estCompteAttente);
}

export function designerCompteAttente(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	compte: string
): Promise<CompteAttente> {
	return api.muter('POST', `${base(cabinet, dossier)}/compte-attente`, estCompteAttente, {
		compte: compte.trim()
	});
}

// --- Propositions de brouillon ----------------------------------------------------------------

export interface LigneProposee {
	ligne_releve: Uuid;
	ligne: number;
	brouillon: Uuid;
	/** `contrepartie` (règle) ou `attente` (statut « à justifier »). */
	nature: string;
	regle: Uuid | null;
	regle_version: number | null;
	compte: string;
	alertes: AlerteLigne[];
}

export interface LigneIgnoree {
	ligne_releve: Uuid;
	ligne: number;
	code: string;
}

export interface PropositionsCreees {
	propositions: LigneProposee[];
	ignorees: LigneIgnoree[];
	avertissements: { ligne_releve: Uuid; brouillon: Uuid; champ: string; code: string }[];
}

export const estPropositionsCreees: Garde<PropositionsCreees> = (v): v is PropositionsCreees =>
	estObjet(v) &&
	tableauDe(
		v.propositions,
		(p): p is LigneProposee =>
			estObjet(p) &&
			estId(p.ligne_releve) &&
			estPositif(p.ligne) &&
			estId(p.brouillon) &&
			estCode(p.nature) &&
			estIdNul(p.regle ?? null) &&
			(p.regle_version == null || estPositif(p.regle_version)) &&
			estNumero(p.compte) &&
			tableauDe(p.alertes, estAlerteLigne)
	) &&
	tableauDe(
		v.ignorees,
		(i): i is LigneIgnoree =>
			estObjet(i) && estId(i.ligne_releve) && estPositif(i.ligne) && estCode(i.code)
	) &&
	tableauDe(
		v.avertissements,
		(a): a is { code: string } =>
			estObjet(a) &&
			estId(a.ligne_releve) &&
			estId(a.brouillon) &&
			estCode(a.champ) &&
			estCode(a.code)
	);

/**
 * Propose des brouillons pour des lignes de l'import (sans `lignes` : celles qui n'ont pas de
 * proposition en cours). Action explicite : le serveur écrit dans le **brouillard** seulement, jamais
 * une écriture validée.
 */
export function proposerBrouillons(
	api: ClientApi,
	cabinet: Uuid,
	dossier: Uuid,
	importId: string,
	lignes?: readonly string[]
): Promise<PropositionsCreees> {
	return api.muter(
		'POST',
		`${base(cabinet, dossier)}/imports/${identifiant(importId)}/propositions`,
		estPropositionsCreees,
		lignes === undefined ? {} : { lignes: lignes.map(identifiant) }
	);
}

/** Date de l'opération valide, pour les corps (jamais de date inventée par l'interface). */
export const dateValide = (d: string): boolean => estDateIso(d);

/** Motifs de refus des relevés, avec leur statut (`erreur.rs`) ; chacun a son message. */
export const MOTIFS_RELEVES = [
	['releve_fichier_trop_grand', 422],
	['releve_octet_nul', 422],
	['releve_encodage_invalide', 422],
	['releve_caractere_de_controle', 422],
	['releve_ligne_trop_longue', 422],
	['releve_trop_de_lignes', 422],
	['releve_trop_de_colonnes', 422],
	['releve_cellule_trop_longue', 422],
	['releve_guillemet_non_ferme', 422],
	['releve_titres_absents', 422],
	['releve_titre_introuvable', 422],
	['releve_colonne_absente', 422],
	['releve_date_invalide', 422],
	['releve_nombre_invalide', 422],
	['releve_profil_illisible', 422],
	['releve_profil_encodage', 422],
	['releve_profil_delimiteur', 422],
	['releve_profil_guillemet', 422],
	['releve_profil_separateur', 422],
	['releve_profil_format_date', 422],
	['releve_profil_date_sans_annee', 422],
	['releve_profil_colonnes_montant', 422],
	['releve_profil_titre', 422],
	['releve_profil_trop_grand', 422],
	['releve_profil_nom', 422],
	['releve_soldes_incoherents', 422],
	['releve_confirmation_invalide', 422],
	['releve_regle_invalide', 422],
	['releve_regle_motif', 422],
	['releve_compte_attente_invalide', 422],
	['releve_profils_max', 409],
	['releve_profil_versions_max', 409],
	['releve_deja_importe', 409],
	['releve_regles_max', 409],
	['releve_regle_versions_max', 409],
	['releve_compte_attente_non_designe', 409],
	['releve_aucune_proposition', 409],
	['piece_ecartee', 409]
] as const;
