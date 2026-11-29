<!--
	Échéances de lignes de tiers (statut, situation, retard et résiduel calculés par le serveur) et
	révision d'une échéance : nouvelle date et motif obligatoire, ajout seul, jamais une
	modification de l'écriture. Sur un conflit (409 `echeance_revision_concurrente`) ou une ligne
	soldée (409 `echeance_soldee`), les échéances de l'écriture sont relues avant toute nouvelle
	tentative.
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		lireEcheances,
		MOTIF_REVISION_OCTETS_MAX,
		reviserEcheance,
		type EcheancesEcriture,
		type LigneEcheance
	} from '#lib/api/echeancier.ts';
	import { longueurOctets } from '#lib/api/texte.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import {
		libelleSituation,
		libelleStatut,
		remplacerLignes,
		revisionDeSaisie
	} from '#lib/echeancier.ts';
	import { tick } from 'svelte';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		regional: Regional;
		ecritures: EcheancesEcriture[];
		/** Numéros d'écriture connus (rendus avec chaque ligne de l'échéancier d'un tiers, pas avec celui d'une écriture). */
		numeros: ReadonlyMap<string, string>;
		/** Libellés d'écriture connus (texte libre) : la colonne n'existe que s'il y en a. */
		libelles?: ReadonlyMap<string, string>;
		/** Tiers affiché (les autres lignes de l'écriture sont masquées), ou `null` : toutes. */
		filtreTiers: string | null;
		noms: ReadonlyMap<string, string>;
		/** Masquage seulement : le serveur refuse la révision hors des rôles admis. */
		peutReviser: boolean;
	}

	let {
		cabinet,
		dossier,
		regional,
		ecritures = $bindable(),
		numeros,
		libelles = new Map(),
		filtreTiers,
		noms,
		peutReviser
	}: Props = $props();

	interface Cible {
		ecriture: Uuid;
		ligne: LigneEcheance;
	}

	let cible = $state<Cible | null>(null);
	let nouvelle = $state('');
	let motif = $state('');
	let problemes = $state<string[]>([]);
	let erreur = $state<ErreurApi | null>(null);
	let information = $state<string | null>(null);
	let enCours = $state(false);
	let champDate = $state<HTMLInputElement>();

	const octets = $derived(longueurOctets(motif));

	// Lignes affichées, par échéance effective croissante (dates ISO : l'ordre du texte).
	const rangees = $derived(
		ecritures
			.flatMap((e) =>
				e.lignes
					.filter((l) => filtreTiers === null || l.tiers === filtreTiers)
					.map((ligne) => ({ ecriture: e, ligne }))
			)
			.sort((a, b) =>
				a.ligne.echeance < b.ligne.echeance ? -1 : a.ligne.echeance > b.ligne.echeance ? 1 : 0
			)
	);

	const nom = (id: string) => noms.get(id) ?? `${id.slice(0, 8)}…`;
	const lien = (id: string) =>
		resolve(`ecriture/?cabinet=${cabinet}&dossier=${dossier}&ecriture=${id}`);

	async function ouvrir(e: EcheancesEcriture, ligne: LigneEcheance): Promise<void> {
		cible = { ecriture: e.id, ligne };
		nouvelle = ligne.echeance;
		motif = '';
		problemes = [];
		erreur = null;
		information = null;
		await tick();
		champDate?.focus();
	}

	function fermer(): void {
		cible = null;
		erreur = null;
		problemes = [];
	}

	/** Relit les échéances d'une écriture et remplace celles que l'écran affiche. */
	async function relire(id: Uuid): Promise<void> {
		const lue = await lireEcheances(api, cabinet, dossier, id);
		ecritures = ecritures.map((e) => (e.id === id ? lue : e));
	}

	async function reviser(evenement: SubmitEvent): Promise<void> {
		evenement.preventDefault();
		if (cible === null) return;
		const lu = revisionDeSaisie(cible.ligne.position, nouvelle, motif);
		problemes = lu.ok ? [] : lu.problemes;
		if (!lu.ok) return;
		enCours = true;
		erreur = null;
		const { ecriture } = cible;
		try {
			// La réponse du serveur porte la ligne révisée : aucune relecture n'est nécessaire, une
			// relecture échouée ne peut donc pas faire passer une révision réussie pour un échec.
			const rendue = await reviserEcheance(api, cabinet, dossier, ecriture, lu.corps);
			ecritures = remplacerLignes(ecritures, rendue);
			information = 'Échéance révisée : la révision est ajoutée à l’historique de la ligne.';
			cible = null;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
			if (e.statut === 409) {
				// Révision concurrente ou ligne soldée : les valeurs affichées sont périmées.
				try {
					await relire(ecriture);
					const a = ecritures
						.find((x) => x.id === ecriture)
						?.lignes.find((l) => l.position === cible?.ligne.position);
					if (a !== undefined && cible !== null) cible = { ecriture, ligne: a };
				} catch (relecture) {
					if (!(relecture instanceof ErreurApi)) throw relecture;
				}
			}
		} finally {
			enCours = false;
		}
	}
</script>

{#if information}
	<div class="message message-succes" role="status"><p>{information}</p></div>
{/if}

{#if rangees.length === 0}
	<p>Aucune échéance à afficher.</p>
{:else}
	<div class="defilement" role="region" aria-label="Échéances">
		<table class="table-edition">
			<caption>Échéances (statut calculé par le serveur)</caption>
			<thead>
				<tr>
					<th scope="col">Écriture</th>
					<th scope="col">N°</th>
					{#if libelles.size > 0}<th scope="col">Libellé</th>{/if}
					{#if filtreTiers === null}<th scope="col">Tiers</th>{/if}
					<th scope="col">Compte</th>
					<th scope="col" class="num">Débit</th>
					<th scope="col" class="num">Crédit</th>
					<th scope="col">Échéance</th>
					<th scope="col" class="num">Résiduel</th>
					<th scope="col">Statut</th>
					<th scope="col">Situation</th>
					{#if peutReviser}<th scope="col">Action</th>{/if}
				</tr>
			</thead>
			<tbody>
				{#each rangees as { ecriture, ligne } (`${ecriture.id}:${ligne.position}`)}
					<tr>
						<td>
							<a class="mono" href={lien(ecriture.id)}>
								{numeros.get(ecriture.id) ?? afficherDate(ecriture.date_comptable, regional)}
							</a>
						</td>
						<td>{ligne.position}</td>
						{#if libelles.size > 0}<td><bdi>{libelles.get(ecriture.id) ?? ''}</bdi></td>{/if}
						{#if filtreTiers === null}<td>{nom(ligne.tiers)}</td>{/if}
						<td class="mono">{ligne.compte}</td>
						<td class="num">
							{ligne.sens === 'debit' ? afficherMontant(ligne.montant, regional) : ''}
						</td>
						<td class="num">
							{ligne.sens === 'credit' ? afficherMontant(ligne.montant, regional) : ''}
						</td>
						<td>
							{afficherDate(ligne.echeance, regional)}
							{#if ligne.revisions.length > 0}
								<details>
									<summary>
										{ligne.revisions.length}
										{ligne.revisions.length > 1 ? 'révisions' : 'révision'}
									</summary>
									<ul>
										{#if ligne.echeance_initiale}
											<li>Échéance initiale : {afficherDate(ligne.echeance_initiale, regional)}</li>
										{/if}
										{#each ligne.revisions as r (r.rang)}
											<li>
												{afficherDate(r.date_operation, regional)} : échéance au
												{afficherDate(r.nouvelle_echeance, regional)}, motif <bdi>{r.motif}</bdi>
											</li>
										{/each}
									</ul>
								</details>
							{/if}
						</td>
						<td class="num">{afficherMontant(ligne.residuel, regional)}</td>
						<td><span class="badge">{libelleStatut(ligne.statut)}</span></td>
						<td>
							{libelleSituation(ligne.situation)}
							{#if ligne.retard_jours !== null && ligne.retard_jours !== undefined}
								({ligne.retard_jours} j de retard)
							{/if}
						</td>
						{#if peutReviser}
							<td>
								<!-- Présentation seulement : ne remplace pas le contrôle du serveur (409 `echeance_soldee`). -->
								{#if ligne.situation !== 'soldee'}
									<button
										type="button"
										class="bouton bouton-secondaire"
										aria-label={`Réviser l’échéance de la ligne ${ligne.position} de l’écriture ${numeros.get(ecriture.id) ?? afficherDate(ecriture.date_comptable, regional)}`}
										onclick={() => ouvrir(ecriture, ligne)}
									>
										Réviser
									</button>
								{/if}
							</td>
						{/if}
					</tr>
				{/each}
			</tbody>
		</table>
	</div>
{/if}

{#if cible}
	<form class="groupe-revision" onsubmit={reviser} novalidate aria-label="Révision d’une échéance">
		<h3>Réviser l’échéance de la ligne {cible.ligne.position}</h3>
		<p class="aide">
			La révision s’ajoute à l’historique avec son motif ; elle ne modifie pas l’écriture validée.
			Le serveur la refuse si la ligne est soldée.
		</p>
		{#if erreur}
			<MessageMetier {erreur} contexte="L’échéance n’a pas été révisée." />
		{/if}
		<div class="champ">
			<label for="revision-date">Nouvelle échéance</label>
			<input
				id="revision-date"
				type="date"
				required
				bind:this={champDate}
				bind:value={nouvelle}
				aria-invalid={problemes.includes('date')}
			/>
			{#if problemes.includes('date')}
				<span class="erreur-champ" role="alert">La date est obligatoire.</span>
			{/if}
		</div>
		<div class="champ">
			<label for="revision-motif">Motif (obligatoire)</label>
			<textarea
				id="revision-motif"
				rows="3"
				bind:value={motif}
				aria-describedby="aide-revision-motif"
				aria-invalid={problemes.includes('motif')}></textarea>
			<span id="aide-revision-motif" class="aide">
				{octets} / {MOTIF_REVISION_OCTETS_MAX} octets. Texte libre, conservé avec la révision ; il n’entre
				pas dans le journal d’audit.
			</span>
			{#if problemes.includes('motif')}
				<span class="erreur-champ" role="alert">
					Le motif est obligatoire, de {MOTIF_REVISION_OCTETS_MAX} octets au plus, sans caractère de contrôle.
				</span>
			{/if}
		</div>
		<div class="barre-actions">
			<button type="submit" class="bouton" disabled={enCours}>Enregistrer la révision</button>
			<button type="button" class="bouton bouton-secondaire" disabled={enCours} onclick={fermer}>
				Annuler
			</button>
		</div>
	</form>
{/if}

<style>
	.erreur-champ {
		color: var(--couleur-erreur);
		font-size: var(--taille-petite);
	}

	textarea {
		padding: var(--espace-2) var(--espace-3);
		border: 1px solid var(--couleur-bordure);
		border-radius: var(--rayon);
		background: var(--couleur-fond);
		color: var(--couleur-texte);
		max-width: 32rem;
		font: inherit;
	}

	.groupe-revision {
		border: 1px solid var(--couleur-separateur);
		border-radius: var(--rayon);
		padding: var(--espace-3) var(--espace-4);
		margin: 0 0 var(--espace-5);
	}
</style>
