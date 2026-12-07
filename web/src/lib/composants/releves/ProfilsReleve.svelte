<!--
	Profils d'import du dossier. Un profil est une DONNÉE (encodage, délimiteur, guillemet, lignes d'en-tête et
	de pied, format de date, séparateurs, colonnes par rang ou par titre, montant signé OU débit et crédit),
	versionnée en ajout seul : une version publiée ne change jamais, un changement publie la suivante.

	Choix d'ergonomie : formulaire de profil de Tryton (`account_statement/view/statement_import_csv_form.xml:8-52` :
	encodage, lignes à sauter, délimiteur, guillemet, format de date, séparateurs, colonnes) ; OCA
	`account_statement_import_sheet_file/models/account_statement_import_sheet_mapping.py:80-94` (colonne de
	montant, signe inversé) et `:139` (colonne débit/crédit) pour le choix « montant signé » ou « débit et
	crédit ». Aucun format de banque n'est livré : le dossier
	décrit ses fichiers. Aucun défaut n'est inventé pour le délimiteur, la date et le séparateur décimal
	(jamais la locale du navigateur ni du serveur). Le serveur valide le profil et refuse ce qui ne va pas.
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		CHAMPS_COLONNES,
		creerProfil,
		ENCODAGES_RELEVE,
		lireProfil,
		listerProfils,
		versionnerProfil,
		type ChampColonne,
		type Profil
	} from '#lib/api/releves.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { traduire } from '#lib/i18n/index.ts';
	import { dateHeure } from '#lib/instants.ts';
	import type { Regional } from '#lib/regional.ts';
	import {
		profilDepuisSaisie,
		SAISIE_PROFIL_VIDE,
		saisieDepuisProfil,
		type ProblemeProfil,
		type SaisieProfil
	} from '#lib/releves.ts';
	import '#lib/styles/editions.css';
	import { tick } from 'svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		profils: readonly Profil[];
		/** Curseur de la page suivante ; `null` : la liste est complète. */
		suivant: string | null;
		regional: Regional;
		peutParametrer: boolean;
		onmaj: () => void;
	}

	let { cabinet, dossier, profils, suivant, regional, peutParametrer, onmaj }: Props = $props();

	// svelte-ignore state_referenced_locally
	let lus = $state<Profil[]>([...profils]);
	// svelte-ignore state_referenced_locally
	let curseur = $state<string | null>(suivant);

	// La page relit la liste après un changement : l'état copié suit les nouvelles données.
	$effect(() => {
		lus = [...profils];
		curseur = suivant;
	});

	async function suite(): Promise<void> {
		if (curseur === null || enCours) return;
		enCours = true;
		erreur = null;
		try {
			const p = await listerProfils(api, cabinet, dossier, curseur);
			const vus = new Set(lus.map((x) => x.id));
			lus = [...lus, ...p.profils.filter((x) => !vus.has(x.id))];
			curseur = p.suivant;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}

	const TITRES_CHAMPS: Record<ChampColonne, string> = {
		date: 'Date d’opération (obligatoire)',
		date_valeur: 'Date de valeur',
		libelle: 'Libellé',
		reference: 'Référence',
		montant: 'Montant signé',
		debit: 'Débit (sortie d’argent)',
		credit: 'Crédit (entrée d’argent)',
		solde: 'Solde après l’opération',
		devise: 'Devise',
		identifiant_transaction: 'Identifiant de transaction'
	};
	const PROBLEMES: Record<ProblemeProfil, string> = {
		nom_vide: 'Le nom du profil est obligatoire.',
		delimiteur: 'Le délimiteur est un seul caractère.',
		format_date: 'Le format de date est obligatoire (par exemple %d/%m/%Y).',
		separateur_decimal: 'Le séparateur décimal est un seul caractère.',
		colonne_date: 'La colonne de la date est obligatoire.',
		colonne_montant: 'Désignez la colonne du montant signé.',
		colonnes_debit_credit: 'Désignez les colonnes de débit et de crédit.',
		lignes_entete: 'Le nombre de lignes d’en-tête est un entier.',
		lignes_pied: 'Le nombre de lignes de pied est un entier.'
	};

	let saisie = $state<SaisieProfil>(structuredClone(SAISIE_PROFIL_VIDE) as SaisieProfil);
	/** Profil dont on publie une nouvelle version ; `null` : création d'un nouveau profil. */
	let versionDe = $state<Profil | null>(null);
	let tente = $state(false);
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let fait = $state<string | null>(null);
	let detail = $state<Profil | null>(null);
	let zone = $state<HTMLElement>();

	const diagnostic = $derived(profilDepuisSaisie(saisie));
	const colonnesVisibles = $derived(
		CHAMPS_COLONNES.filter((c) =>
			c === 'montant'
				? saisie.modeMontant === 'signe'
				: c === 'debit' || c === 'credit'
					? saisie.modeMontant === 'debit_credit'
					: true
		)
	);

	function nouvelleVersion(p: Profil): void {
		versionDe = p;
		saisie = saisieDepuisProfil(p.nom, p.profil);
		fait = null;
		erreur = null;
	}
	function annuler(): void {
		versionDe = null;
		saisie = structuredClone(SAISIE_PROFIL_VIDE) as SaisieProfil;
		tente = false;
	}

	async function voirVersions(p: Profil): Promise<void> {
		erreur = null;
		try {
			detail = await lireProfil(api, cabinet, dossier, p.id);
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		}
	}

	async function publier(e: SubmitEvent): Promise<void> {
		e.preventDefault();
		tente = true;
		erreur = null;
		fait = null;
		if (enCours || !diagnostic.ok) return;
		enCours = true;
		try {
			const rendu =
				versionDe === null
					? await creerProfil(api, cabinet, dossier, diagnostic.nom, diagnostic.profil)
					: await versionnerProfil(
							api,
							cabinet,
							dossier,
							versionDe.id,
							diagnostic.nom,
							diagnostic.profil
						);
			fait = `Profil « ${rendu.nom} » enregistré : version ${rendu.version}.`;
			annuler();
			detail = null;
			onmaj();
		} catch (err) {
			if (!(err instanceof ErreurApi)) throw err;
			erreur = err;
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}
</script>

<section aria-labelledby="titre-profils">
	<h2 id="titre-profils">Profils d’import</h2>
	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}<MessageMetier {erreur} contexte="Le profil n’a pas été enregistré." />{/if}
		{#if fait}<div class="message message-succes" role="status"><p>{fait}</p></div>{/if}
	</div>
	{#if lus.length === 0}
		<p>Aucun profil d’import. Un profil décrit comment lire un type de fichier de relevé.</p>
	{:else}
		<div class="defilement" role="region" aria-label="Profils d’import">
			<table class="table-edition">
				<caption>Profils d’import (dernière version de chacun)</caption>
				<thead>
					<tr>
						<th scope="col">Nom</th>
						<th scope="col">Version</th>
						<th scope="col">Encodage</th>
						<th scope="col">Format de date</th>
						<th scope="col">Créé le</th>
						<th scope="col"><span class="sr-only">Actions</span></th>
					</tr>
				</thead>
				<tbody>
					{#each lus as p (p.id)}
						<tr>
							<th scope="row"><bdi>{p.nom}</bdi></th>
							<td>{p.version}</td>
							<td class="mono">{p.profil.encodage}</td>
							<td class="mono">{p.profil.format_date}</td>
							<td>{dateHeure(p.cree_le, regional)}</td>
							<td>
								<button
									type="button"
									class="bouton bouton-secondaire"
									onclick={() => voirVersions(p)}
								>
									Versions
								</button>
								{#if peutParametrer}
									<button
										type="button"
										class="bouton bouton-secondaire"
										onclick={() => nouvelleVersion(p)}
									>
										Nouvelle version
									</button>
								{/if}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
	{#if curseur !== null}
		<p class="aide">{traduire('releve.suite_tronquee')}</p>
		<p>
			<button type="button" class="bouton bouton-secondaire" disabled={enCours} onclick={suite}>
				Charger la suite des profils
			</button>
		</p>
	{/if}
	{#if detail !== null && detail.versions !== undefined}
		<p class="aide">
			Versions de « <bdi>{detail.nom}</bdi> » (ajout seul, une version publiée ne change jamais) :
			{detail.versions.map((v) => `${v.version} (${dateHeure(v.cree_le, regional)})`).join(', ')}.
		</p>
	{/if}

	{#if peutParametrer}
		<h3>{versionDe === null ? 'Créer un profil' : `Nouvelle version de « ${versionDe.nom} »`}</h3>
		<form onsubmit={publier} novalidate>
			<div class="grille-filtre">
				<div class="champ">
					<label for="profil-nom">Nom</label>
					<input
						id="profil-nom"
						type="text"
						bind:value={saisie.nom}
						maxlength="100"
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="profil-encodage">Encodage</label>
					<select id="profil-encodage" bind:value={saisie.encodage}>
						{#each ENCODAGES_RELEVE as e (e)}<option value={e}>{e}</option>{/each}
					</select>
				</div>
				<div class="champ">
					<label for="profil-delim">Délimiteur (un caractère ; tabulation : la coller)</label>
					<input
						id="profil-delim"
						type="text"
						bind:value={saisie.delimiteur}
						maxlength="1"
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="profil-guillemet">Guillemet (vide : aucun)</label>
					<input
						id="profil-guillemet"
						type="text"
						bind:value={saisie.guillemet}
						maxlength="1"
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="profil-entete">Lignes d’en-tête (la dernière porte les titres)</label>
					<input
						id="profil-entete"
						type="text"
						inputmode="numeric"
						bind:value={saisie.lignesEntete}
					/>
				</div>
				<div class="champ">
					<label for="profil-pied">Lignes de pied ignorées</label>
					<input id="profil-pied" type="text" inputmode="numeric" bind:value={saisie.lignesPied} />
				</div>
				<div class="champ">
					<label for="profil-date">Format de date (avec année : %d/%m/%Y, %Y-%m-%d…)</label>
					<input id="profil-date" type="text" bind:value={saisie.formatDate} autocomplete="off" />
				</div>
				<div class="champ">
					<label for="profil-dec">Séparateur décimal</label>
					<input
						id="profil-dec"
						type="text"
						bind:value={saisie.separateurDecimal}
						maxlength="1"
						autocomplete="off"
					/>
				</div>
				<div class="champ">
					<label for="profil-mil">Séparateur de milliers (facultatif)</label>
					<input
						id="profil-mil"
						type="text"
						bind:value={saisie.separateurMilliers}
						maxlength="1"
						autocomplete="off"
					/>
				</div>
			</div>
			<label class="choix-bom">
				<input type="checkbox" bind:checked={saisie.signeInverse} />
				Signe inversé (le fichier compte les sorties positives)
			</label>
			<fieldset class="groupe">
				<legend>Colonnes : rang (0 = première colonne) ou titre de la colonne</legend>
				<div class="choix">
					<label class="choix-bom">
						<input type="radio" name="mode-montant" value="signe" bind:group={saisie.modeMontant} />
						Montant signé
					</label>
					<label class="choix-bom">
						<input
							type="radio"
							name="mode-montant"
							value="debit_credit"
							bind:group={saisie.modeMontant}
						/>
						Débit et crédit séparés
					</label>
				</div>
				<div class="grille-filtre">
					{#each colonnesVisibles as champ (champ)}
						<div class="champ">
							<label for={`profil-col-${champ}`}>{TITRES_CHAMPS[champ]}</label>
							<input
								id={`profil-col-${champ}`}
								type="text"
								bind:value={saisie.colonnes[champ]}
								autocomplete="off"
							/>
						</div>
					{/each}
				</div>
			</fieldset>
			{#if tente && !diagnostic.ok}
				<ul class="message message-erreur" role="alert">
					{#each diagnostic.problemes as p (p)}<li>{PROBLEMES[p]}</li>{/each}
				</ul>
			{/if}
			<div class="barre-actions">
				<button type="submit" class="bouton" disabled={enCours}>
					{versionDe === null ? 'Créer le profil' : 'Publier la version'}
				</button>
				{#if versionDe !== null}
					<button type="button" class="bouton bouton-secondaire" onclick={annuler}>Annuler</button>
				{/if}
			</div>
		</form>
	{/if}
</section>
